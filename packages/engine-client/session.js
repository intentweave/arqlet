// A layout session (provisional): one graph, its current snapshot, and the changes sent to the engine as operations on
// it, so that unchanged parts keep their place. Pure: no DOM, no fetch; `run` is the engine (`loadEngine`) or a worker
// (`workerRun`).
//
// The engine refuses a change to an older snapshot ("Stale view request"); the session adds the snapshot's revision and
// layout version to every change, runs changes one after the other on the newest snapshot, and never applies an answer
// that was overtaken: after a new `import`, or `reset`, a change still under way resolves to `{ok: false, stale: true}`.

import {columnsOfScene} from './columns.js';

// Request ids count per wrapper, and every wrapper reads all messages of its worker: two wrappers on one worker would take
// each other's answers for their own (#881). The second is refused.
const claimedWorkers = new WeakSet();
function claimWorker(worker) {
  if (claimedWorkers.has(worker)) throw Error('This worker already has a workerRun (or workerRefineRun): share that run, or start another worker with createEngineWorker()');
  claimedWorkers.add(worker);
}

/**
 * Wraps a worker of `createEngineWorker` as an asynchronous `run`: each request gets an id, and the answer with that id
 * resolves it. Progressive publications are passed to `onPublication(requestId, message)`.
 */
/**
 * Provisional: a refinement engine for `createViewController({refine})` on its own worker (`createEngineWorker`), so that
 * refinement never waits behind the interactive steps: `(request, {onPublication, signal}) => Promise<answer>`, with the
 * intermediate results of a progressive request (`refineProgressive`) handed to that request's `onPublication`. An
 * aborted request resolves at once as cancelled; the worker finishes it in the background and its answer is dropped.
 */
export function workerRefineRun(worker) {
  claimWorker(worker);
  let next = 0;
  const waiting = new Map();
  worker.addEventListener('message', ({data}) => {
    const pending = waiting.get(data?.requestId);
    if (!pending) return;
    if (data.publication !== undefined) { pending.onPublication?.(data.publication); return; }
    waiting.delete(data.requestId);
    const {requestId, ...response} = data;
    pending.resolve(response);
  });
  return (request, {onPublication, signal} = {}) => new Promise(resolve => {
    const requestId = ++next;
    if (signal?.aborted) { resolve({ok: false, cancelled: true}); return; }
    waiting.set(requestId, {resolve, onPublication});
    signal?.addEventListener('abort', () => {
      if (waiting.delete(requestId)) resolve({ok: false, cancelled: true});
    }, {once: true});
    worker.postMessage({requestId, request});
  });
}

export function workerRun(worker, {onPublication} = {}) {
  claimWorker(worker);
  let next = 0;
  const waiting = new Map();
  worker.addEventListener('message', ({data}) => {
    const pending = waiting.get(data?.requestId);
    if (!pending) return;
    if (data.publication !== undefined) { onPublication?.(data.requestId, data); return; }
    waiting.delete(data.requestId);
    const {requestId, ...response} = data;
    pending(response);
  });
  const post = (message, {signal} = {}) => new Promise(resolve => {
    const requestId = ++next;
    // Provisional (#353): an aborted call answers `cancelled` at once and its answer is dropped when it arrives (the worker
    // runs it to its end: there is no way to stop a call inside the WASM module).
    if (signal?.aborted) { resolve(cancelled()); return; }
    waiting.set(requestId, resolve);
    signal?.addEventListener('abort', () => {
      if (waiting.get(requestId) === resolve) { waiting.set(requestId, () => {}); resolve(cancelled()); }
    }, {once: true});
    worker.postMessage({requestId, ...message});
  });
  const run = request => post({request});
  // Provisional (ADR 0019, step 3): a session kept in the worker; its requests leave the snapshot out.
  run.openSession = async () => {
    const opened = await post({session: 'open'});
    if (!opened.ok) throw Error(opened.error);
    return {
      run: (request, options) => post({session: opened.session, request}, options),
      close: () => post({session: opened.session, close: true}),
      // Provisional (ADR 0019, step 4): the columns arrive as transferred buffers, copied once in the worker.
      columns: async () => {
        const answer = await post({session: opened.session, columns: true});
        if (!answer.ok) throw Error(answer.error);
        return answer.columns;
      },
      // Provisional: an overview request answered with typed arrays (see `createEngine`'s `overview`).
      overview: request => post({session: opened.session, request, overview: true}),
    };
  };
  // Provisional (ADR 0033 step 2, #366): a source and its views kept in the worker (see `createEngine`'s `openSource`; here every
  // call is asynchronous). The views share the source's graph and read structures inside the worker's module.
  run.openSource = async (graph, {id: sourceId, sharedStaging, lenses, lensSet, record} = {}) => {
    const opened = await post({source: 'open', ...(graph === undefined || graph === null ? {} : {graph}), ...(sourceId === undefined ? {} : {id: sourceId}), ...(sharedStaging === false ? {sharedStaging} : {}),
      ...(lenses ? {lenses} : {}), ...(lensSet ? {lensSet} : {}), ...(record ? {record} : {})});
    if (!opened.ok) throw Error(opened.error);
    const {source: id, ok, views: restored, ...info} = opened;
    const makeView = (viewId, state) => ({
      id: viewId, sourceId: id, opened: state,
      run: (request, init) => post({view: viewId, request}, init),
      descriptor: (record = {}) => post({view: viewId, request: {op: 'descriptor', ...record}}),
      // Provisional (#430): a lens view's overview and snapshot.
      overview: (request = {}, init) => post({view: viewId, request: {op: 'overview', ...request}}, init),
      exportLens: ({full} = {}, init) => post({view: viewId, request: {op: 'exportLens', ...(full ? {full: true} : {})}}, init),
      // Provisional (#376): `find`, `details` (in the lens's terms) and `query` (answered by the source) on a lens view.
      find: (request, init) => post({view: viewId, request: {op: 'find', ...request}}, init),
      details: (request, init) => post({view: viewId, request: {op: 'details', ...request}}, init),
      query: (request, init) => post({view: viewId, request: {op: 'query', ...request}}, init),
      close: () => post({view: viewId, close: true}),
    });
    return {
      id, info,
      // The lens views of a source opened from a `lensSet` (provisional, #430), in the set's order.
      views: (restored ?? []).map(({view, ...state}) => makeView(view, state)),
      write: (request, options) => post({source: id, request}, options),
      // Provisional (#366, #402): `query`, `neighbourhood`, `details` and `find` on the whole graph, without a view.
      read: (request, options) => post({source: id, read: request}, options),
      // Provisional (#430): registers lenses (`{name: definition | null}`), and the snapshot of all lens views of the source.
      setLenses: lensesToSet => post({source: id, request: {op: 'lenses', lenses: lensesToSet}}),
      exportLenses: ({full, derived} = {}) => post({source: id, request: {op: 'exportLenses', ...(full ? {full: true} : {}), ...(derived ? {derived} : {})}}),
      lensPlaces: ({lens} = {}) => post({source: id, request: {op: 'lensPlaces', ...(lens ? {lens} : {})}}),
      openView: async ({limit, options, scene, layout, descriptor, viewKey, lens, lensDef, selection, catchUp, layoutOn, overview, snapshot, carryFrom} = {}) => {
        const answer = await post({source: id, openView: {...(limit === undefined ? {} : {limit}), ...(options ? {options} : {}), ...(scene === false ? {scene: false} : {}), ...(layout ? {layout} : {}),
          ...(descriptor ? {descriptor} : {}), ...(viewKey ? {viewKey} : {}), ...(lens ? {lens} : {}), ...(lensDef ? {lensDef} : {}), ...(selection ? {selection} : {}), ...(catchUp ? {catchUp} : {}), ...(layoutOn ? {layoutOn} : {}),
          ...(overview ? {overview} : {}), ...(snapshot ? {snapshot} : {}), ...(carryFrom === undefined ? {} : {carryFrom})}});
        if (!answer.ok) {
          if (answer.unknown === 'view' || answer.stale) return answer;
          throw Error(answer.error);
        }
        const {view: viewId, ...state} = answer;
        return makeView(viewId, state);
      },
      cache: request => post({source: id, cache: request}),
      close: () => post({source: id, close: true}),
    };
  };
  return run;
}

/** The most nodes an import selects for its view (the engine's `MAX_VIEW_LIMIT`); the default of `import`'s limit. */
export const MAX_VIEW_LIMIT = 10000;

/**
 * Provisional (ADR 0019): a backend as an asynchronous `run`. Requests go to `${base}/op` (one native computation each);
 * `openSession()` keeps a session in the backend (`${base}/session`), whose requests leave the snapshot out. `fetchImpl`
 * replaces `fetch` (tests, other transports). The playground's backend (`apps/playground/server.py`) answers both.
 */
export function httpRun(base = '/api', {fetchImpl = globalThis.fetch} = {}) {
  const post = async (path, body, {signal} = {}) => {
    if (signal?.aborted) return cancelled();
    let response;
    try {
      response = await fetchImpl(`${base}/${path}`, {
        method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body), ...(signal ? {signal} : {}),
      });
    } catch (error) {
      // Provisional (#353): an aborted call is dropped on the way; the backend still finishes it (its time limit bounds it).
      if (signal?.aborted) return cancelled();
      throw error;
    }
    try { return await response.json(); } catch { return signal?.aborted ? cancelled() : {ok: false, error: `HTTP ${response.status}`}; }
  };
  const run = request => post('op', request);
  run.openSession = async () => {
    const opened = await post('session', {session: 'open'});
    if (!opened.ok) throw Error(opened.error);
    return {
      run: (request, options) => post('session', {session: opened.session, request}, options),
      close: () => post('session', {session: opened.session, close: true}),
    };
  };
  return run;
}

/**
 * Creates a session on `run` (synchronous or asynchronous). `onChange(snapshot)` is called after every applied change.
 *
 * Where the engine can keep a session (`run.openSession`, which `loadEngine` and `workerRun` provide), the snapshot
 * stays in the engine (ADR 0019): requests carry only the change, answers bring the scene, and `snapshot` is the
 * session's state (`revision`, `layoutVersion`, `collapsedIds`); `exportSnapshot()` gives the whole snapshot. `resident`
 * chooses: `'auto'` (default) where the engine can, `true` always (an error without it), `false` never (every request
 * sends the snapshot, as before 0.4).
 */
let dragCounter = 0;

// Provisional (#278): the options of the demand protocol, left out when not given.
const budgetOf = ({maxSteps, overBudget}) => ({
  ...(maxSteps !== undefined ? {maxSteps} : {}), ...(overBudget !== undefined ? {overBudget} : {}),
});
const demandOf = ({maxDemand, maxDemandIds, round}) => ({
  ...(maxDemand !== undefined ? {maxDemand} : {}), ...(maxDemandIds !== undefined ? {maxDemandIds} : {}),
  ...(round !== undefined ? {round} : {}),
});

// Provisional (#294): while the engine defers the layout, the state says so (`layoutPending`, the revision its drawing belongs
// to, how many patches are waiting); a state without these fields has a drawing of its own revision.
const pendingOf = answer => (answer.layoutPending === true
  ? {layoutPending: true, layoutRevision: answer.layoutRevision, pendingPatches: answer.pendingPatches} : {});

// Provisional (#250, ADR 0023 S2): what every engine (the WASM module and its worker, `@arqlet/node`, the backend's session
// API) answers for a session it no longer has: evicted for the byte limit, lost in a restart, recycled.
const UNKNOWN_SESSION = 'Unknown session';
// Provisional (#353): what a call answers when its `AbortSignal` was aborted (the engine's own answer for a call it stopped has the same
// fields).
const cancelled = () => ({ok: false, cancelled: true, error: 'cancelled'});
// What the engine answers to a request for the view of a session that has none yet (nothing imported or loaded).
// How often a recovery (the rebuild, and the request repeated on the rebuilt session) starts again when the engine drops the
// session once more meanwhile (#328); a session that keeps being lost is reported.
const RECOVERY_ATTEMPTS = 3;
const NO_VIEW = /^The session has no view yet/;
const isUnknown = answer => answer?.ok === false && answer.error === UNKNOWN_SESSION;
// Requests that never change the session; and reads that change it only when they made a pending layout (`laidOut`).
const NEVER_CHANGE = new Set(['estimate', 'memory', 'changesSince', 'content', 'exportRows', 'diffRows', 'rowsToChange', 'hold', 'holdBudget', 'lookup', 'join', 'openIndex', 'closeIndex', 'exportIndex']);
const READS = new Set(['scene', 'columns', 'export', 'trace', 'neighbourhood', 'details', 'find', 'peek', 'digest',
  'compactBookmark', 'readBookmark', 'query']);
// Requests that change the source graph itself (a lean checkpoint then needs the new graph, see `checkpoint`).
const SOURCE_CHANGES = new Set(['patch', 'change', 'diff', 'add', 'liftRow', 'dropRow', 'import', 'load', 'queryWrite']);
// Provisional (#448): the fields of a scope answer that the session result carries besides `snapshot`.
const SCOPE_FIELDS = ['scope', 'scopeKey', 'storeRevision', 'completeness', 'stubs', 'boundary', 'boundaryCounts', 'reparented',
  'rounds', 'expanded', 'added', 'page', 'refreshed', 'changed', 'previousStoreRevision', 'diff', 'released',
  // The budgets a scope was opened with and what an eviction under it did (#618, #662): kept in every answer that has them.
  'budget', 'payloadBudget', 'scopeSize', 'evicted', 'absent',
  // Display fields (ADR 0049 section 3): what the scene marks missing, demanded in the same ok answer.
  'demand', 'demandSize'];
const scopeFieldsOf = answer => Object.fromEntries(SCOPE_FIELDS.filter(key => answer[key] !== undefined).map(key => [key, answer[key]]));
// The most rounds `openScopeWith` and `expandScopeWith` take by default: a scope of `h` hops needs `h + 1` (at most 17).
const DEFAULT_MAX_ROUNDS = 20;
// A rough size of a journal entry: graphs and snapshots by their counts, the rest by their text.
function weigh(request) {
  let bytes = 0;
  for (const [key, value] of Object.entries(request)) {
    if (key === 'graph' || key === 'snapshot') bytes += ((value?.nodes ?? value?.graph?.nodes)?.length ?? 0) * 256;
    else bytes += JSON.stringify(value)?.length ?? 0;
  }
  return bytes;
}

/**
 * Provisional (#342): the columnar form of one side of a `payload` `set` from rows (`{id: {key: value}}`, the object form):
 * `{ids, columns: {key: [value per id, null where the id has none]}}`. `null` in a column means no value; a row that holds an
 * explicit `null` keeps no value for that key (use the object form to store a null). Same content as the object form.
 */
export function columnarSet(rows) {
  const ids = Object.keys(rows);
  // No prototype: a key such as `__proto__` is an ordinary column, never a write to `Object.prototype`.
  const columns = Object.create(null);
  ids.forEach((id, i) => {
    const row = rows[id] ?? {};
    // As the object form: a row maps keys to values (a string or a list would spread into index columns).
    if (typeof row !== 'object' || Array.isArray(row)) throw new TypeError(`columnarSet: the row of ${id} must map keys to values`);
    for (const [key, value] of Object.entries(row)) {
      if (value === null || value === undefined) continue;
      // JSON writes NaN and Infinity as null: the object form would store a null, a column would leave the key out.
      if (typeof value === 'number' && !Number.isFinite(value)) throw new TypeError(`columnarSet: ${key} of ${id} is not a finite number`);
      (columns[key] ??= new Array(ids.length).fill(null))[i] = value;
    }
  });
  return {ids, columns};
}

// Provisional (#913): the column contract of a batch (docs/integration-guide.md): the columns of `arqlet_model::GraphColumns`, by name.
const NO_STRING = 0xffffffff;
const encoder = new TextEncoder();

/**
 * Provisional (#913): the binary frame of a column batch (the body of `build.appendColumns`, see `crates/runtime/src/build_frame.rs`):
 * one string table and little-endian `u32` columns, with no JSON per node. Throws for a column of the wrong length, an entry that is not
 * a string (or null where a column allows it) and a weight that is not a whole number below 2^32 - 1.
 */
export function encodeColumnBatch(columns) {
  const list = name => columns[name] ?? [];
  const [nodeIds, edgeIds] = [list('nodeIds'), list('edgeIds')];
  const [n, m] = [nodeIds.length, edgeIds.length];
  for (const [name, of, expected] of [['nodeKinds', 'nodeIds', n], ['nodeLabels', 'nodeIds', n], ['nodeParents', 'nodeIds', n],
    ['edgeKinds', 'edgeIds', m], ['edgeSources', 'edgeIds', m], ['edgeTargets', 'edgeIds', m]]) {
    if (list(name).length !== expected) throw Error(`Column length mismatch: column ${name} has ${list(name).length} entries, ${of} has ${expected}`);
  }
  const weights = list('edgeWeights');
  if (weights.length !== 0 && weights.length !== m) throw Error(`Column length mismatch: column edgeWeights has ${weights.length} entries, edgeIds has ${m}`);
  const index = new Map();
  const ends = [0];
  let text = new Uint8Array(4096);
  let used = 0;
  const intern = (value, name, nullable, row) => {
    if (value === null && nullable) return NO_STRING;
    if (typeof value !== 'string') throw TypeError(`column ${name} must hold strings${nullable ? ' or null' : ''}`);
    // `encodeInto` writes U+FFFD for a lone surrogate, and two ids could become one.
    if (typeof value.isWellFormed === 'function' ? !value.isWellFormed() : /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/.test(value)) {
      throw TypeError(`column ${name} row ${row}: the string has a lone surrogate (not UTF-8)`);
    }
    let i = index.get(value);
    if (i !== undefined) return i;
    if (used + value.length * 3 > text.length) {
      const bigger = new Uint8Array(Math.max(text.length * 2, used + value.length * 3));
      bigger.set(text.subarray(0, used));
      text = bigger;
    }
    used += encoder.encodeInto(value, text.subarray(used)).written;
    i = ends.length - 1;
    ends.push(used);
    index.set(value, i);
    return i;
  };
  const words = new Uint32Array(4 * n + 4 * m + (weights.length ? m : 0));
  let at = 0;
  for (const [name, nullable] of [['nodeIds'], ['nodeKinds'], ['nodeLabels'], ['nodeParents', true], ['edgeIds'], ['edgeKinds'], ['edgeSources'], ['edgeTargets', true]]) {
    list(name).forEach((value, row) => { words[at++] = intern(value, name, nullable, row); });
  }
  for (const w of weights) {
    if (w !== null && !(Number.isInteger(w) && w >= 0 && w < NO_STRING)) throw TypeError('column edgeWeights must hold whole numbers below 4294967295 or null');
    words[at++] = w ?? NO_STRING;
  }
  const strings = ends.length - 1;
  const out = new Uint8Array(32 + 4 * (strings + 1) + words.length * 4 + used);
  const view = new DataView(out.buffer);
  [1, strings, used, n, m, weights.length ? 1 : 0, 0, 0].forEach((w, i) => view.setUint32(i * 4, w, true));
  ends.forEach((e, i) => view.setUint32(32 + i * 4, e, true));
  const wordsAt = 32 + 4 * (strings + 1);
  words.forEach((w, i) => view.setUint32(wordsAt + i * 4, w, true));
  out.set(text.subarray(0, used), wordsAt + words.length * 4);
  return out;
}

// The framed call of an engine session: `runFramed` of a WASM session, `framed` of a native one (`@arqlet/node`); null where it has none.
const framedCall = handle => {
  const name = ['runFramed', 'framed'].find(n => typeof handle[n] === 'function');
  return name ? handle[name].bind(handle) : null;
};

// The chunks of an iterable joined into one buffer (a streamed record where a whole file is needed).
const gather = async chunks => {
  const parts = [];
  let size = 0;
  for await (const chunk of chunks) {
    if (!(chunk instanceof Uint8Array)) throw TypeError('a chunk of the stream is not a Uint8Array');
    parts.push(chunk);
    size += chunk.length;
  }
  const out = new Uint8Array(size);
  let at = 0;
  for (const part of parts) { out.set(part, at); at += part.length; }
  return out;
};

export function createSession(engine, {onChange, resident: wanted = 'auto', recovery: recoveryOption = false, index: indexOption, writes: writesOption, maxBytes: maxBytesOption} = {}) {
  if (maxBytesOption !== undefined && !(Number.isSafeInteger(maxBytesOption) && maxBytesOption >= 1)) throw Error('maxBytes must be a whole number of at least 1');
  if (writesOption !== undefined && writesOption !== 'copy' && writesOption !== 'inPlace') throw Error('writes must be "copy" or "inPlace"');
  // Provisional (ADR 0041, decision 5, addendum): handed to `openSession` only when set, so that the default call stays what it was.
  const openArgs = writesOption === undefined && maxBytesOption === undefined ? [] : [{...(writesOption === undefined ? {} : {writes: writesOption}), ...(maxBytesOption === undefined ? {} : {maxBytes: maxBytesOption})}];
  // Provisional (#590): the byte cap, in band (`sessionLimit`) so that every engine and host takes it (the native engine takes it on
  // open as well; the request is then the same cap again). A session that is not resident has no cap: it holds nothing in the engine.
  const openOn = async engine => {
    const resident = await engine.openSession(...openArgs);
    if (maxBytesOption !== undefined) {
      const limit = await resident.run({op: 'sessionLimit', maxBytes: maxBytesOption});
      if (!limit.ok) { await resident.close?.(); throw Error(limit.error); }
    }
    return resident;
  };
  // The engine and, when resident, its session: replaced by `recycle` (a new worker, ADR 0023 R7).
  let run = engine;
  let snapshot = null;
  let generation = 0;
  // Snapshots kept by mark when the session is not resident (#148); a resident session keeps them in the engine.
  let kept = [];
  let marks = 0;
  let queue = Promise.resolve();
  // The `index` option's request (resolved once it ran): a reset of the queue (import, load) starts after it, not before.
  let indexInit = Promise.resolve();
  const scenes = new WeakMap();
  if (wanted === true && !run.openSession) throw Error('This engine has no resident sessions');
  const resident = wanted === true || (wanted === 'auto' && typeof run.openSession === 'function');
  let opened = resident ? openOn(run) : null;
  if (recoveryOption && !resident) throw Error('recovery needs a resident session');
  const recoveryOptions = recoveryOption ? (recoveryOption === true ? {} : recoveryOption) : null;
  const recovers = recoveryOptions !== null;
  const {checkpoint: policy = 'auto', overhead = 0.25, maxJournal = 64, maxJournalBytes = 8 << 20,
    source: sourceOf, onRecover} = recoveryOptions ?? {};
  // Where the host can give the source graph back (`source`), it is not kept here by default (a whole graph per session).
  const keepSource = recoveryOptions?.keepSource ?? sourceOf === undefined;
  if (!['auto', 'journal', 'change', 'manual'].includes(policy)) throw TypeError("recovery.checkpoint is 'auto', 'journal', 'change' or 'manual'");
  // What recovery keeps (provisional, #250): `base` is the state to start from (`import`: the request, which holds the graph;
  // or `checkpoint`: a snapshot, lean when the host holds the graph, with the content and the change log's number), `journal`
  // the requests that changed the session since, replayed in order. `graph`/`digest`: the source graph held here and its
  // fingerprint, once the engine said it. `epoch` counts recoveries, so concurrent calls that all found the session gone
  // recover it once.
  // `baseMs` is what laying the import out took (a recovery from the import repeats it), `journalMs` what the journaled requests
  // took (a replay repeats them), `checkpointMs` what the last checkpoint took: the policy 'auto' renews the checkpoint when
  // the replay would cost more than `checkpointMs / overhead`, so staying recoverable costs at most `overhead` of the time the
  // changes take (an expensive change gets a checkpoint right after it, cheap ones share one).
  // `state`: what the engine session was at last: `revision`, `layoutVersion`, the change log's `sequence` and the content's
  // `contentRevision`, each as far as the answers said (a replay is checked against it). `mark`: the largest mark `keep` gave
  // (marks are never reused, so a session started again continues the count). `unreplayable`: why a replay would not be
  // the same session (a refine by wall clock) until the next checkpoint. `wantCheckpoint`: a checkpoint should be taken soon.
  // `cpFailures`/`cpWait`: a failing checkpoint is not retried at every step.
  const rec = {baseMs: 0, journalMs: 0, checkpointMs: null, base: null, journal: [], bytes: 0, mode: null, index: null, graph: null, digest: null, sourceChanged: false, state: null,
    failed: null, epoch: 0, recoveries: 0, checkpoints: 0, last: null, lastCheckpoint: null, mark: 0, unreplayable: null,
    wantCheckpoint: false, cpFailures: 0, cpWait: 0};
  // What the numbers of a state were after an answer: the latest the answers gave (a replay follows the same rule).
  const follow = (state, answer) => ({...state,
    ...(answer.revision !== undefined ? {revision: answer.revision, layoutVersion: answer.layoutVersion} : {}),
    ...(answer.sequence !== undefined ? {sequence: answer.sequence} : {}),
    ...(answer.contentRevision !== undefined ? {contentRevision: answer.contentRevision} : {})});
  // The numbers a base starts from (a checkpoint or a load names them; an import does not).
  const startOf = base => ({sequence: base.sequence, contentRevision: base.content?.contentRevision});
  const keepState = answer => { rec.state = follow(rec.state ?? {}, answer); };
  const newBase = (base, answer) => {
    rec.base = {...base, mode: rec.mode, index: rec.index};
    rec.state = follow(startOf(base), answer);
    rec.unreplayable = null;
    rec.wantCheckpoint = false;
    rec.cpFailures = 0;
    rec.cpWait = 0;
    rec.journal = [];
    rec.bytes = 0;
    rec.journalMs = 0;
    rec.baseMs = 0;
    rec.sourceChanged = false;
    rec.failed = null;
  };
  // Remembers a request the engine applied, in the order it applied it (a refused one changed nothing).
  const record = (asked, answer, ms, fileBytes) => {
    let request = asked;
    // Provisional (#497): a batch is journaled as its commit, one `change` (the engine's `batch.replay`), not as its writes; `begin`,
    // `write` and `abort` change nothing outside the batch. The bulk `properties` request is journaled as it is.
    if (asked.op === 'batch') {
      const replay = answer.batch?.replay;
      if (replay !== undefined) delete answer.batch.replay;
      if (asked.action === 'commit') {
        if (replay === undefined) return;
        request = replay;
      } else if (asked.action !== 'properties') return;
    }
    // Provisional (#588): the build buffer lives in the engine session only. A seal makes the session what the batches made it;
    // nothing is kept to replay them from, so recovery says so instead of rebuilding something else.
    if (asked.op === 'build') {
      if (asked.action === 'seal') {
        rec.base = null;
        rec.journal = [];
        rec.bytes = 0;
        rec.failed = 'A session built with the build buffer cannot be recovered yet: build it again';
      }
      return;
    }
    const op = request.op;
    if (NEVER_CHANGE.has(op) || (op === 'release' && request.hold !== undefined) || (READS.has(op) && answer.laidOut !== true)) return;
    if (op === 'layoutMode') {
      if (request.mode === undefined) return;
      rec.mode = request.mode;
    }
    // The configured property indexes (#344) are a setting of the engine session, kept like the layout mode.
    // It is journaled too (the setting of a base is the one at its start; later calls replay in order).
    // A report without keys changes nothing: not journaled, not replayed.
    if (op === 'index') {
      if (request.keys === undefined) return;
      rec.index = request.keys.length ? request.keys : null;
    }
    // A diff that only completed the payload marks (`changed`) changed the session without a new revision.
    if (op === 'diff' && !(request.apply && (answer.applied || answer.changed))) return;
    // A `queryWrite` that was not applied (`apply: false`, or nothing to change) is a read.
    if (op === 'queryWrite' && answer.applied !== true) return;
    if (op === 'keep' && Number.isSafeInteger(answer.mark)) rec.mark = Math.max(rec.mark, answer.mark);
    // Provisional (#448): a scope session is rebuilt from blocks the host holds, not from a graph; recovery does not replay it.
    // #1218: a lens that kept its blocks in the scope is such a change too.
    if (op === 'openScope' || op === 'expandScope' || op === 'refreshScope' || op === 'evictScope' || (op === 'lens' && answer.retained)) {
      rec.base = null;
      rec.journal = [];
      rec.bytes = 0;
      rec.failed = 'A scope session cannot be recovered yet: open the scope again';
      return;
    }
    if (op === 'import') {
      rec.graph = keepSource ? request.graph : null;
      rec.digest = null;
      newBase({kind: 'import', request: {...request, ...(keepSource ? {} : {graph: undefined})}, nextMark: rec.mark}, answer);
      rec.baseMs = ms;
      return;
    }
    // Provisional (#827): the snapshot file is the base (kept in memory: its size) until a checkpoint replaces it; a recovery loads it again.
    if (op === 'load' && request.bytes === true) {
      rec.graph = null;
      rec.digest = null;
      newBase({kind: 'file', bytes: fileBytes, nextMark: Math.max(request.nextMark ?? 0, rec.mark)}, answer);
      return;
    }
    if (op === 'load' && request.keep !== true) {
      // The loaded snapshot is the base, with the content and the log's number it came with (a recovery loads them again).
      // A whole snapshot is only a base until the next checkpoint can make it lean, when the host gives the graph back.
      rec.graph = null;
      rec.digest = null;
      const whole = request.snapshot?.sourceGraph !== undefined && request.snapshot?.sourceGraph !== null;
      newBase({kind: 'checkpoint', snapshot: request.snapshot, graph: keepSource && request.source ? request.source : null,
        content: request.content ?? null, sequence: request.sequence, nextMark: Math.max(request.nextMark ?? 0, rec.mark)}, answer);
      if (whole && !keepSource && sourceOf) rec.wantCheckpoint = true;
      return;
    }
    if ((op === 'refine' || op === 'refineProgressive') && request.budgetMs !== undefined) {
      // A wall-clock budget stops where the machine's speed says: the same request on another run gives another layout.
      rec.unreplayable = 'A refine with budgetMs (wall clock) ran since the last checkpoint; replaying it would not give the same layout (use workBudget, or take a checkpoint)';
    }
    if (!rec.base) return;
    rec.journal.push(request);
    rec.journalMs += ms;
    rec.bytes += weigh(request);
    if (SOURCE_CHANGES.has(op)) rec.sourceChanged = true;
    keepState(answer);
    // A journal that grows while a layout stays pending cannot be shortened by a checkpoint (it would make the layout): past
    // eight times the limit the session stops being recoverable until one can be taken, instead of growing without end.
    if (rec.bytes > 8 * maxJournalBytes && answer.layoutPending === true) {
      rec.base = null;
      rec.journal = [];
      rec.bytes = 0;
      rec.journalMs = 0;
      rec.unreplayable = null;
      rec.failed = 'The journal outgrew its limit while a layout was pending; take a checkpoint (session.layout() first)';
    }
  };

  // Starts the engine session again from what is kept (see `rec`): the layout mode, the base, then the journal; refuses
  // when the result is not the state the session was in. Runs on `fresh`, not yet visible to any call.
  const rebuild = async fresh => {
    const base = rec.base;
    if (!base) throw Error(rec.failed ?? 'Nothing is kept to recover from');
    const need = (answer, what) => {
      if (!answer.ok) throw Object.assign(Error(`${what}: ${answer.error ?? 'refused'}`), {gone: isUnknown(answer)});
      return answer;
    };
    if (base.mode) need(await fresh.run({op: 'layoutMode', mode: base.mode}), 'layoutMode');
    if (base.index) need(await fresh.run({op: 'index', keys: base.index}), 'index');
    let last;
    if (base.kind === 'import') {
      const graph = base.request.graph ?? await sourceOf?.({reason: 'import'});
      if (!graph) throw Error('The imported graph is not kept (keepSource: false) and recovery.source gave none');
      last = need(await fresh.run({...base.request, graph, scene: false, ...(base.nextMark ? {nextMark: base.nextMark} : {})}), 'import');
    } else if (base.kind === 'file') {
      if (!framedCall(fresh)) throw Error('The engine has no framed call (runFramed or framed) to load the snapshot file again');
      last = need((await framedCall(fresh)({op: 'load', bytes: true, scene: false, ...(base.nextMark ? {nextMark: base.nextMark} : {})}, base.bytes)).answer, 'load');
    } else {
      const lean = base.snapshot.sourceDigest !== undefined && base.snapshot.sourceDigest !== null;
      const graph = base.graph ?? (lean ? await sourceOf?.({reason: 'checkpoint', digest: base.snapshot.sourceDigest}) : null);
      if (lean && !graph) throw Error('The checkpoint is lean and recovery.source gave no graph for it');
      last = need(await fresh.run({op: 'load', scene: false,
        snapshot: lean || !graph ? base.snapshot : {...base.snapshot, sourceGraph: graph},
        ...(lean ? {source: graph} : {}), ...(base.content ? {content: base.content} : {}),
        ...(base.sequence !== undefined ? {sequence: base.sequence} : {}), ...(base.nextMark ? {nextMark: base.nextMark} : {})}), 'load');
    }
    let got = follow(startOf(base), last);
    for (const entry of rec.journal) {
      last = need(await fresh.run({...entry, scene: false}), `replay of ${entry.op}`);
      got = follow(got, last);
    }
    const state = rec.state;
    if (state) {
      for (const key of ['revision', 'layoutVersion', 'sequence', 'contentRevision']) {
        if (got[key] !== state[key]) {
          throw Error(`The recovered session is at ${key} ${got[key]}, expected ${state[key]}`);
        }
      }
    }
    return {kind: base.kind, replayed: rec.journal.length};
  };
  // The request a session that no longer exists answered as unknown: reopens it once (calls that find it gone meanwhile wait
  // for that one), then the request is repeated once. Resolves `{ok}`.
  const reopen = (seen, old) => {
    if (seen !== rec.epoch) return Promise.resolve({ok: true});
    if (rec.failed) return Promise.resolve({ok: false, error: rec.failed});
    if (rec.unreplayable) return Promise.resolve({ok: false, error: rec.unreplayable});
    rec.epoch++;
    const started = Date.now();
    const work = (async () => {
      Promise.resolve(old.close?.()).catch(() => {});
      // The rebuilt session is idle between two replayed requests, so the engine may drop it for its byte limit while other
      // sessions run (#328): a rebuild that finds its session gone starts again, a few times (the replay is deterministic).
      for (let attempt = 1; ; attempt++) {
        const fresh = await openOn(run);
        try {
          const done = await rebuild(fresh);
          rec.recoveries++;
          rec.last = {...done, ms: Date.now() - started};
          onRecover?.({...rec.last});
          return fresh;
        } catch (error) {
          await Promise.resolve(fresh.close?.()).catch(() => {});
          if (!error.gone || attempt >= RECOVERY_ATTEMPTS) throw error;
        }
      }
    })();
    // After a failed recovery the dead handle stays: its answers are unknown, and no request tries again.
    opened = work.catch(() => old);
    return work.then(() => ({ok: true}), error => { rec.failed = `Recovery failed: ${error.message}`; return {ok: false, error: rec.failed}; });
  };
  const lost = error => ({ok: false, evicted: true, recoveryFailed: true, error});
  // A request to the engine session; with recovery, a session the engine no longer has is rebuilt and the request repeated once.
  // Provisional (#827): a request with `bytes` (a `load` of a snapshot file) or `format: 'binary'` (an `export` of one) goes through the
  // engine's framed call; the file of the answer is `answer.file`.
  const engineRun = async (request, signal, bytes) => {
    const seen = rec.epoch;
    const handle = await opened;
    const started = performance.now();
    const framed = bytes !== undefined || request.format === 'binary' || request.op === 'exportIndex' || (request.op === 'build' && request.action === 'checkpoint');
    let file;
    const send = async (h, init) => {
      if (!framed) return h.run(request, init);
      if (bytes !== undefined && !(bytes instanceof Uint8Array)) return loadStream(h, request, bytes);
      const call = framedCall(h);
      if (!call) return {ok: false, error: 'The engine has no framed call (runFramed or framed): a binary snapshot needs one'};
      const framedAnswer = await call(request, bytes);
      file = framedAnswer.bytes;
      return framedAnswer.answer;
    };
    let answer = await send(handle, signal ? {signal} : undefined);
    const ms = performance.now() - started;
    if (recovers && isUnknown(answer)) {
      // The recovered session can be dropped again before the request reaches it (#328, the limit is shared with sessions
      // running meanwhile): recover and repeat, up to `RECOVERY_ATTEMPTS` times, then report it.
      let from = seen;
      let dead = handle;
      for (let attempt = 1; isUnknown(answer); attempt++) {
        if (attempt > RECOVERY_ATTEMPTS) return lost('The session was lost again right after it was recovered; the request was not repeated again');
        const outcome = await reopen(from, dead);
        if (!outcome.ok) return lost(outcome.error);
        // The epoch and the handle are read together, before waiting: a recovery started meanwhile by another request
        // belongs to a later epoch, so the next round joins it instead of closing its handle.
        from = rec.epoch;
        dead = await opened;
        answer = await send(dead, signal ? {signal} : undefined);
      }
    }
    if (recovers && answer.ok) record(request, answer, ms, bytes);
    if (file !== undefined && answer.ok) answer.file = file;
    return answer;
  };
  // A call on the session handle itself (`columns`), recovered and repeated once the same way.
  const withHandle = async use => {
    const seen = rec.epoch;
    const handle = await opened;
    try { return await use(handle); } catch (error) {
      if (!recovers || error?.message !== UNKNOWN_SESSION) throw error;
      const outcome = await reopen(seen, handle);
      if (!outcome.ok) throw Error(outcome.error);
      return use(await opened);
    }
  };

  // Provisional (#294): a read that needs the drawing (`find`, `keep`, `export`, …) makes a pending layout in the engine and says
  // so in `layoutState` (the state the session is in now); the session takes it over, so its next change is not refused as stale.
  const adopt = answer => {
    const state = answer?.layoutState;
    if (!state) return answer;
    const {layoutState: _state, ...rest} = answer;
    snapshot = {revision: state.revision, layoutVersion: state.layoutVersion, collapsedIds: state.collapsedIds};
    onChange?.(snapshot);
    return rest;
  };
  // Provisional (#1133): a `load` of a snapshot file that is fed as it is read (an iterable of `Uint8Array`), through the engine
  // session's `loadChunks`: the file is never held whole. A chunk the engine refuses ends the load (the session is as it was) and
  // its refusal is the answer; so is a stream that ends too soon.
  const loadStream = async (h, request, chunks) => {
    if (typeof h.loadChunks !== 'function') return {ok: false, error: 'The engine has no streamed load (loadChunks): load the file as one buffer'};
    const loading = h.loadChunks(request);
    try {
      for await (const chunk of chunks) {
        if (!(chunk instanceof Uint8Array)) { loading.abort(); return {ok: false, error: 'badBinary: a chunk of the stream is not a Uint8Array'}; }
        const fed = await loading.feed(chunk);
        if (!fed.ok) return fed;
      }
      return await loading.finish();
    } catch (error) {
      loading.abort();
      throw error;
    }
  };
  // The engine call: with a resident session, the request goes to it and its answer is turned into the shape of an
  // answer with a snapshot (the state), its scene remembered for that state.
  // Provisional (#497): the batch this session has open, with the recovery epoch it was begun in. A rebuilt engine session
  // (recovery, eviction) has no batch: it is dropped and the host is told (`lost`), never silently begun again or replayed.
  let openBatch = null;
  const batchRun = (action, extra = {}) => enqueue(async () => {
    if (!resident) return {ok: false, error: 'batch needs a resident session'};
    // A resident session whose engine session was loaded outside this wrapper (#903) has no state here: the engine answers for itself.
    const lostBatch = () => { openBatch = null; return {ok: false, lost: true, error: 'The batch was lost when the engine session was rebuilt or lost; begin again (nothing of it was applied)'}; };
    const needsOpen = action === 'write' || action === 'commit' || action === 'abort';
    if (needsOpen && openBatch && openBatch.epoch !== rec.epoch) return lostBatch();
    const answer = await call({op: 'batch', action, ...(action === 'begin' && extra.expectedRevision === undefined && snapshot ? {expectedRevision: snapshot.revision} : {}),
      ...extra, ...(action === 'commit' && recovers ? {journal: true} : {})});
    if (!answer.ok) {
      if (needsOpen && openBatch && (openBatch.epoch !== rec.epoch || isUnknown(answer))) return lostBatch();
      return /^Stale (batch|edit revision)/.test(answer.error ?? '') ? {...answer, stale: true} : answer;
    }
    if (action === 'begin') openBatch = {epoch: rec.epoch};
    else if (action === 'commit' || action === 'abort') openBatch = null;
    return answer;
  });
  // The open build's number (`begin` answers it; every other `build` request carries it, unless the caller names one).
  let buildId = null;
  const buildRun = (action, init = {}, after = answer => answer, bytes) => enqueue(async () => {
    if (!resident) return {ok: false, error: 'build needs a resident session'};
    // Provisional (#838): `signal` (an AbortSignal) of an `append` is not part of the request; see `build.append` in session.d.ts.
    const {signal, ...rest} = init;
    const answer = await call({...(action !== 'begin' && action !== 'resume' && buildId !== null ? {buildId} : {}), ...rest, op: 'build', action},
      bytes === undefined && signal === undefined ? undefined : {...(bytes === undefined ? {} : {bytes}), ...(signal ? {signal} : {})});
    if (!answer.ok) return answer;
    if (action === 'begin' || action === 'resume') buildId = answer.build?.buildId ?? null;
    else if (action === 'abort' || action === 'seal') buildId = null;
    return after(answer);
  });
  // Provisional (ADR 0057): a read that names a held revision carries the host's clock, so that the hold lasts while it is read.
  const clock = init => (init.hold !== undefined || init.base?.hold !== undefined || init.head?.hold !== undefined) && init.nowMs === undefined
    ? {...init, nowMs: Date.now()} : init;
  const call = async (request, {signal, bytes} = {}) => {
    // Provisional (#353): a call whose signal is aborted before it is sent is not sent. Aborted while it runs, a native session
    // stops a read between its steps (`@arqlet/node`), a worker or a backend drops the answer; every one answers
    // `{ok: false, cancelled: true, error: 'cancelled'}` and leaves the session as it was. A WASM engine on this thread cannot be
    // interrupted: its call runs to the end and the aborted signal only discards the answer.
    if (signal?.aborted) return cancelled();
    if (!resident) {
      const answer = await (signal ? run(request, {signal}) : run(request));
      return signal?.aborted ? cancelled() : answer;
    }
    // A `load` carries the snapshot it loads; every other request leaves the snapshot in the engine.
    const {snapshot: _sent, ...stripped} = request;
    const rest = request.op === 'load' ? request : stripped;
    const answer = adopt(await engineRun(rest, signal, bytes));
    if (signal?.aborted && answer.ok !== false) return cancelled();
    // The row operations (#592, #588) answer the rows with their own revisions: the answer is the page, not a state.
    if (!answer.ok || answer.revision === undefined || answer.hashVersion !== undefined || answer.hold !== undefined) return answer;
    const state = {revision: answer.revision, layoutVersion: answer.layoutVersion, collapsedIds: answer.collapsedIds,
      ...pendingOf(answer)};
    if (answer.scene) scenes.set(state, answer.scene);
    // The change log's number and the content's revision of a source change (ADR 0023, R1 and R2), when the answer has them.
    return {ok: true, snapshot: state, ...(answer.sequence !== undefined ? {sequence: answer.sequence} : {}),
      // Provisional (#827): the source graph's digest a `load` of a snapshot with its layout pending answers.
      ...(answer.digest !== undefined ? {digest: answer.digest} : {}),
      // Provisional (#827): the import a loaded snapshot was made by (`load` answers its options, view limit and node count).
      ...(request.op === 'load' && answer.options !== undefined ? {stored: {options: answer.options, limit: answer.limit ?? null, nodes: answer.nodes ?? null}} : {}),
      ...(answer.contentRevision !== undefined ? {contentRevision: answer.contentRevision} : {}),
      // Provisional (ADR 0039): the change a `queryWrite` describes, its counters and what it removes.
      ...(answer.change !== undefined ? {change: answer.change, counters: answer.counters, removed: answer.removed, applied: answer.applied} : {}),
      // Provisional (#349): an import whose view is a selection says what it keeps and leaves out.
      ...(answer.kept !== undefined ? {kept: answer.kept, ...(answer.dropped !== undefined ? {dropped: answer.dropped} : {})} : {}),
      // Provisional (#727): what a `toggle` with `start.carry` says it did to the places (only the keys the answer has).
      ...Object.fromEntries(['moved', 'added', 'removed', 'declined'].filter(k => answer[k] !== undefined).map(k => [k, answer[k]])),
      // Provisional (#497): what a `batch` request answers (the commit's net change, the open batch's counts).
      ...(answer.batch !== undefined ? {batch: answer.batch} : {}),
      // Provisional (#588): what a sealed build says it was made of.
      ...(answer.build !== undefined ? {build: answer.build} : {}),
      // Provisional (ADR 0054, S1): what a `fold` did, and a write's recommendation to fold.
      ...Object.fromEntries(['folded', 'fold', 'reason', 'foldRecommended', 'compactRecommended'].filter(k => answer[k] !== undefined).map(k => [k, answer[k]])),
      // Provisional (#448, ADR 0043): what `openScope` (with `open`) and `expandScope` answer besides the state.
      ...(answer.scopeKey !== undefined || answer.expanded !== undefined || answer.refreshed !== undefined
        || answer.evicted !== undefined ? scopeFieldsOf(answer) : {})};
  };

  // Takes the checkpoint (`rec.base`): the engine's state as a snapshot, lean when this side holds the source graph (then
  // only the view's state crosses; `omitSource`), with the content and the change log's number, and empties the journal.
  // Runs in the queue, never while a layout is pending (an export would make it: the kept state would be laid out and the
  // session would no longer be where an unevicted one is). Cost: one export of the view's size, the source's digest
  // (one pass over the graph), the content. A failure keeps the base and journal as they were.
  const takeCheckpoint = async mine => {
    if (!recovers || !snapshot || mine !== generation) return {ok: false, error: 'Nothing to checkpoint'};
    if (snapshot.layoutPending) return {ok: true, skipped: 'layoutPending'};
    const started = Date.now();
    const held = rec.graph !== null || sourceOf !== undefined;
    // Whole (with the digest) when the source changed since the graph held here or none is held; otherwise lean, checked
    // against the digest once the engine has given it.
    const leanAsked = held && !rec.sourceChanged;
    const exported = await engineRun({op: 'export', omitSource: true,
      ...(leanAsked ? (rec.digest ? {haveDigest: rec.digest} : {}) : {haveDigest: ''})});
    if (!exported.ok) return exported;
    const content = await engineRun({op: 'content', marks: true});
    if (!content.ok) return content;
    if (mine !== generation) return {ok: false, stale: true};
    const taken = exported.snapshot;
    if (taken.revision !== snapshot.revision || taken.layoutVersion !== snapshot.layoutVersion) {
      return {ok: false, error: 'The session changed while its checkpoint was taken'};
    }
    let graph = rec.graph;
    let whole = taken;
    if (!exported.lean) {
      // The graph came with the snapshot: hold it here (unless the host gives it back, `keepSource: false`: then the
      // snapshot is made lean with the digest, which the engine checks the host's graph against), and keep the snapshot without it.
      graph = taken.sourceGraph ?? null;
      const {sourceGraph: _graph, ...rest} = taken;
      whole = rest;
      if (!keepSource && sourceOf && graph !== null && exported.sourceDigest && (taken.sourceBounded === undefined || taken.sourceBounded === null)) {
        whole = {...rest, sourceDigest: exported.sourceDigest};
        graph = null;
      }
    }
    if (!exported.lean && graph === null && !whole.sourceDigest) return {ok: false, error: 'The engine gave no source graph'};
    rec.graph = keepSource || !sourceOf ? graph : null;
    rec.digest = exported.sourceDigest ?? null;
    const empty = !content.loaded && content.contentRevision === 0 && !Object.keys(content.nodes ?? {}).length && !Object.keys(content.edges ?? {}).length;
    const {ok: _ok, sequence, nextMark, ...table} = content;
    rec.mark = Math.max(rec.mark, nextMark ?? 0);
    rec.base = {kind: 'checkpoint', snapshot: whole, graph: sourceOf && (exported.lean || !graph) ? null : graph, mode: rec.mode, index: rec.index,
      content: empty ? null : table, sequence, nextMark: rec.mark};
    rec.state = {...rec.state, ...startOf(rec.base)};
    rec.unreplayable = null;
    rec.wantCheckpoint = false;
    rec.journal = [];
    rec.bytes = 0;
    rec.journalMs = 0;
    rec.baseMs = 0;
    rec.sourceChanged = false;
    rec.checkpoints++;
    rec.checkpointMs = Date.now() - started;
    return {ok: true, lean: exported.lean === true, ms: rec.checkpointMs};
  };
  // After a step: a checkpoint when the policy says so, queued behind the step (its answer is not held back).
  const afterStep = () => {
    if (!recovers || policy === 'manual' || !rec.base || snapshot?.layoutPending) return;
    const heavy = rec.journal.length >= maxJournal || rec.bytes >= maxJournalBytes;
    if (rec.cpWait > 0) { rec.cpWait--; return; }
    const forced = rec.wantCheckpoint || rec.unreplayable !== null;
    const due = forced ? true : policy === 'change' ? rec.base.kind !== 'checkpoint' || rec.journal.length > 0
      // Lazy (#826): an import nobody changed yet takes no checkpoint (its export costs a pass over the whole source, and a
      // session that is only read would pay it for nothing); the first change renews it when the replay would cost more.
      : policy === 'auto' ? heavy || (rec.journal.length > 0
        && rec.baseMs + rec.journalMs >= (rec.checkpointMs ?? 50) / overhead)
      : heavy;
    if (!due) return;
    const mine = generation;
    // A checkpoint that fails is tried again after 2, 4, ... 64 steps, not at every step.
    const failed = () => { rec.cpFailures++; rec.cpWait = Math.min(2 ** rec.cpFailures, 64); };
    queue = queue.then(() => takeCheckpoint(mine)).then(r => {
      if (r.ok && !r.skipped) { rec.lastCheckpoint = r; rec.cpFailures = 0; rec.cpWait = 0; } else if (!r.ok && !r.stale) failed();
    }).catch(failed);
  };

  // Runs `step` after every change before it; its answer counts only if no import or reset came in between.
  const enqueue = step => {
    const mine = generation;
    const result = queue.then(async () => {
      if (mine !== generation) return {ok: false, stale: true, error: 'The session was reset.'};
      const answer = await step();
      if (mine !== generation) return {ok: false, stale: true, error: 'The session was reset.'};
      if (answer?.ok && answer.snapshot && !answer.unchanged) {
        snapshot = answer.snapshot;
        onChange?.(snapshot);
      }
      return answer;
    });
    queue = result.catch(() => {});
    result.then(afterStep, () => {});
    return result;
  };

  // A request that replaces the engine's snapshot (`load`): sent with its snapshot (`call` leaves the snapshot out, for the
  // operations that work on the session's own); the answer is turned into the shape of an answer with a snapshot.
  // It goes through `call` (and so `engineRun`): a load is journaled, becomes the base of a recovery, and a session found gone is recovered.
  const takeOver = async (request, bytes) => {
    const answer = await call(request, bytes === undefined ? {} : {bytes});
    if (answer.ok && !answer.snapshot) return {ok: false, error: 'load gave no state'};
    return answer;
  };

  // A change to the current snapshot; called inside a queued step.
  const send = (request, init) => {
    if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
    return call({
      ...request,
      snapshot,
      expectedRevision: snapshot.revision,
      expectedLayoutVersion: snapshot.layoutVersion,
    }, init);
  };
  const change = request => enqueue(() => send(request));
  // Provisional (#727): `{carry}` of a toggle is the request's `start.carry` (`true`, `'required'` or `{tolerance}`).
  const carryStart = options => (options?.carry === undefined ? {} : {start: {carry: options.carry}});

  const collapsed = id => (snapshot?.collapsedIds ?? []).includes(id);
  // Toggles `id` only when it is not yet in the wanted state, decided and sent in one step.
  const ensure = (id, wantCollapsed) => enqueue(() => (collapsed(id) === wantCollapsed
    ? {ok: true, snapshot, unchanged: true}
    : send({op: 'toggle', nodeId: id})));

  // Provisional (#344, item 7): the property indexes the session is configured with from the start; sent before any other
  // request (the queue is ordered), kept by recovery like `index()`. An engine without the operation answers `ok: false`,
  // which is ignored: the session then works lazily as ever.
  if (indexOption !== undefined) {
    if (!Array.isArray(indexOption)) throw TypeError('index is an array of property keys');
    // Put in the queue itself, not through `enqueue`: an `import` right after creation resets the generation, which would drop it.
    if (resident && indexOption.length) {
      // The base of recovery has it from the start; the request itself goes first in every queue that follows.
      rec.index = indexOption;
      indexInit = call({op: 'index', keys: indexOption}).then(() => {}, () => {});
      queue = indexInit;
    }
  }

  // Provisional (#448): the demand loop of `openScope` / `expandScope` against a host's `loadBlocks(demand, {revision, round})`, which
  // answers the blocks (a list, or `{ok, blocks}` as `referenceBlocks`). Every round repeats the request with all blocks so far.
  const driveScope = async (ask, loadBlocks, {maxRounds = DEFAULT_MAX_ROUNDS, revision, signal} = {}) => {
    if (typeof loadBlocks !== 'function') throw TypeError('loadBlocks is a function: (demand) => blocks');
    if (!Number.isInteger(maxRounds) || maxRounds < 1) throw TypeError('maxRounds is a positive integer');
    const blocks = [];
    const held = new Set();
    let round;
    for (let n = 1; n <= maxRounds; n++) {
      if (signal?.aborted) return cancelled();
      const answer = await ask({blocks: [...blocks], ...(round === undefined ? {} : {round})});
      if (answer.ok || answer.error !== 'demand') return answer;
      if (n === maxRounds) return {ok: false, error: 'demandRounds', maxRounds, demand: answer.demand, demandSize: answer.demandSize};
      let loaded;
      try {
        loaded = await loadBlocks(answer.demand, {round: answer.demand.round, ...(revision === undefined ? {} : {revision}), ...(signal ? {signal} : {})});
      } catch (error) {
        return {ok: false, error: `loadBlocks failed: ${error?.message ?? error}`, demand: answer.demand};
      }
      if (signal?.aborted) return cancelled();
      const more = Array.isArray(loaded) ? loaded : loaded?.blocks;
      if (!Array.isArray(more) || loaded?.ok === false) return {ok: false, error: loaded?.error ?? 'loadBlocks gave no blocks', demand: answer.demand};
      // A block whose nodes are all held already adds nothing: repeats do not pile up over the rounds.
      for (const block of more) {
        const ids = Array.isArray(block?.ids) ? block.ids : null;
        if (ids && ids.length && ids.every(id => held.has(id))) continue;
        for (const id of ids ?? []) held.add(id);
        blocks.push(block);
      }
      round = answer.demand.round;
    }
  };
  const scopeRequest = (op, body, {blocks, round, maxDemand, revision, storeRevision, fields, subtreeBlocks}) => ({op, ...body,
    ...(blocks?.length ? {blocks} : {}), ...(round !== undefined ? {round} : {}), ...(maxDemand !== undefined ? {maxDemand} : {}),
    ...(revision !== undefined ? {revision} : {}), ...(storeRevision !== undefined ? {storeRevision} : {}), ...(fields ? {fields} : {}),
    ...(subtreeBlocks ? {subtreeBlocks: true} : {})});
  const openScope = (scope, init = {}) => {
    const {options, layout, scene, budget, payloadBudget, autoPage, graphForm, signal} = init;
    if (!resident) return Promise.resolve({ok: false, error: 'openScope needs a resident session'});
    return enqueue(() => call(scopeRequest('openScope', {open: true, scope, ...(options ? {options} : {}),
      ...(layout ? {layout} : {}), ...(budget ? {budget} : {}), ...(payloadBudget !== undefined ? {payloadBudget} : {}),
      ...(scene === false ? {scene: false} : {}), ...(graphForm ? {graphForm} : {}),
      ...(autoPage !== undefined ? {autoPage} : {})}, init), {signal}));
  };
  const expandScope = (options = {}, init = {}) => {
    const {signal} = init;
    if (!resident) return Promise.resolve({ok: false, error: 'expandScope needs a resident session'});
    return enqueue(() => send(scopeRequest('expandScope', options, init), {signal}));
  };
  const evictScope = (options = {}, init = {}) => {
    const {signal} = init;
    if (!resident) return Promise.resolve({ok: false, error: 'evictScope needs a resident session'});
    return enqueue(() => send(scopeRequest('evictScope', options, init), {signal}));
  };
  const refreshScope = (storeRevision, options = {}, init = {}) => {
    const {signal} = init;
    if (!resident) return Promise.resolve({ok: false, error: 'refreshScope needs a resident session'});
    return enqueue(() => send(scopeRequest('refreshScope', {...options, storeRevision}, init), {signal}));
  };

  return {
    /** The current snapshot, or null before the first import. */
    get snapshot() { return snapshot; },

    /**
     * Lays out `graph` (nodes with `parentId` are containers) and starts the session on it. `limit` is the most nodes
     * the first view selects (default: all, at most `MAX_VIEW_LIMIT`; containers beyond it start collapsed); `options` are layout options (`docs/configuration.md`).
     * Any change still under way is dropped. `layout: 'defer'` (provisional, #350, resident sessions) leaves the first layout
     * for the first request that needs the drawing. `graphForm: 'compact'` (provisional, #605, resident sessions, with `layout: 'defer'`
     * and a `limit` below the graph's size) holds the whole graph as interned columns; such a session serves `memory` and refuses
     * the rest, naming the operation (`error: 'graphForm'`). The default, `'flat'`, is never sent.
     */
    import(graph, {limit = Math.min(graph.nodes.length, MAX_VIEW_LIMIT), options, layout, graphForm} = {}) {
      // A new view does not wait for the changes still under way: they resolve as stale.
      generation++;
      queue = indexInit;
      kept = [];
      return enqueue(() => call({op: 'import', graph, limit, ...(options ? {options} : {}), ...(layout ? {layout} : {}), ...(graphForm ? {graphForm} : {})}));
    },

    /**
     * Provisional: continues from `snapshot` (a host made it: a drag, a refinement, a document it loaded), after the changes
     * queued before; with a resident session the engine takes it over (`load`).
     */
    load(snapshot, {reset = false} = {}) {
      // With `reset` (another view) it does not wait for the changes still under way: they resolve as stale.
      // The same graph keeps the snapshots kept for `recall` (#148); another one (`reset`) drops them.
      if (reset) {
        generation++;
        queue = indexInit;
        kept = [];
      }
      return enqueue(() => (resident ? takeOver({op: 'load', snapshot, keep: !reset}) : {ok: true, snapshot}));
    },

    /**
     * Provisional (#305): starts the session on a stored whole snapshot (what `exportSnapshot` gave, possibly in an earlier
     * process): the engine takes it over and answers the state without a scene (the host asks for the scene when it needs it).
     * Anything queued before is dropped, as for `import`. `content` (`{contentRevision, nodes, edges, loaded?}`) and
     * `sequence` (the change log's number) are those of `content()` of the session the snapshot came from: with them the
     * restored session equals it (without them the content is empty and the log starts at 0). The snapshot must carry its
     * source graph (a lean one cannot be continued by `diff`). A resident session only; a stored snapshot of another engine version is not checked here (the
     * source cache does).
     */
    restore(stored, {content, sequence} = {}) {
      if (!resident) return Promise.resolve({ok: false, error: 'restore needs a resident session'});
      generation++;
      queue = indexInit;
      kept = [];
      return enqueue(() => takeOver({op: 'load', scene: false, snapshot: stored,
        ...(sequence !== undefined ? {sequence} : {}), ...(content ? {content} : {})}));
    },

    /**
     * Provisional (#148): keeps the current snapshot under a mark, `{ok, mark}` (the same mark while it is unchanged), at
     * most `limit` (default 32) of them, the oldest dropped first. With a resident session the engine keeps them (only the
     * mark crosses); otherwise this session does. A new import drops them.
     */
    keep({limit = 32} = {}) {
      return enqueue(async () => {
        if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
        if (resident) return call({op: 'keep', limit});
        const last = kept.at(-1);
        if (last && last.snapshot === snapshot) return {ok: true, mark: last.mark};
        kept.push({mark: ++marks, snapshot});
        if (kept.length > limit) kept.splice(0, kept.length - limit);
        return {ok: true, mark: marks};
      });
    },

    /**
     * Provisional (#148): makes the snapshot kept under `mark` current again (its geometry as it was) under the next layout
     * version. `{ok: false, evicted: true}` when it is no longer kept, `{ok: false, changed: true}` when the graph changed
     * since (another revision); then lay out again from the decisions (`restore`).
     */
    recall(mark) {
      return enqueue(async () => {
        if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
        if (resident) return call({op: 'recall', mark});
        const entry = kept.find(k => k.mark === mark);
        if (!entry) return {ok: false, evicted: true, error: `The snapshot of mark ${mark} is no longer kept`};
        if (entry.snapshot.revision !== snapshot.revision) {
          return {ok: false, changed: true, error: `The graph changed since mark ${mark}`};
        }
        return {ok: true, snapshot: {...entry.snapshot, layoutVersion: snapshot.layoutVersion + 1}};
      });
    },

    /** Drops the snapshot; changes still under way resolve as stale. */
    reset() {
      generation++;
      snapshot = null;
      kept = [];
      rec.base = null;
      rec.journal = [];
      rec.bytes = 0;
      rec.failed = null;
    },

    /** Whether container `id` is collapsed in the current snapshot. */
    isCollapsed: collapsed,

    /** Collapses or expands container `id`. */
    toggle(id, options) { return change({op: 'toggle', nodeId: id, ...carryStart(options)}); },

    /** Provisional (#727): collapses or expands many containers in one layout: `containers` is `'all'`, `{depth}` (the containers at that level), `{below}` (levels 0 to below-1, #825) or a list of ids. */
    toggleContainers(containers, to, options) { return change({op: 'toggle', containers, to, ...carryStart(options)}); },

    /**
     * Provisional (#1153): draws an edge from the row `rowId` of node `nodeId` to the node the row names (`target`); `edge` is
     * `{id, kind, label?, endLabels?}`. The boxes keep their places; `moved` and `declined` say where they cannot.
     */
    liftRow(nodeId, rowId, edge) { return change({op: 'liftRow', nodeId, rowId, edge}); },

    /** Provisional (#1153): takes the edge `liftRow` drew from the row away again. */
    dropRow(nodeId, rowId) { return change({op: 'dropRow', nodeId, rowId}); },

    /** Expands container `id`; `{ok: true, unchanged: true}` when it is open already. */
    expand(id) { return ensure(id, false); },

    /** Collapses container `id`; `{ok: true, unchanged: true}` when it is collapsed already. */
    collapse(id) { return ensure(id, true); },

    /**
     * Any other change of the engine's protocol, for example `{op: 'direction', nodeId, direction: 'tb'}`,
     * `{op: 'configure', options}` or `{op: 'add', sourceId, label}`. The snapshot and the expected versions are added.
     */
    apply(request) { return change(request); },

    /**
     * Provisional (path cut-out): the paths from `from` to `to` in the current snapshot (read only, nothing changes):
     * `{ok, found, reversed, length, nodes, edges, visible: {nodes, routes}, distance}`. `mode`: `shortest` (default) or
     * `all`. `edgeKinds`: follow only edges of these kinds (default: every edge). Provisional (#353): `maxSteps` and
     * `overBudget: 'answer'` bound the search as for `neighbourhood` (steps: edge ends of the nodes expanded); a cut answer is
     * an empty trace with `truncated: true` (no path found within the budget). `signal` cancels the call.
     */
    async trace(from, to, {mode = 'shortest', edgeKinds, maxSteps, overBudget, signal} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'trace', snapshot, from, to, mode, ...(edgeKinds ? {edgeKinds} : {}),
        ...budgetOf({maxSteps, overBudget})}, {signal});
    },

    /**
     * Provisional (#844): everything on the paths between any two of the nodes `nodeIds` (at least two different ones), up to
     * `hops` edges each (0 to 1000; default no limit), in one call: the union of `trace` with `mode: 'all'` over all ordered
     * pairs. The answer is that of `trace` (`nodes` and `edges` listed once, `found` false without a path between two members).
     * `edgeKinds`, `maxSteps`, `overBudget` and `signal` as for `trace`.
     */
    async traceSet(nodeIds, {hops, edgeKinds, maxSteps, overBudget, signal} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'trace', snapshot, nodeIds, ...(hops === undefined ? {} : {hops}),
        ...(edgeKinds ? {edgeKinds} : {}), ...budgetOf({maxSteps, overBudget})}, {signal});
    },

    /**
     * Provisional: the nodes within `hops` edges (default 1) of `nodeId` (a node id or a list), read only:
     * `{ok, nodes, edges, hops, visible: {nodes, routes}, distance}` as for `trace`; `nodes` can go to `reveal`.
     * `direction`: `out`, `in` or `both` (default); `edgeKinds`: follow only edges of these kinds.
     */
    /**
     * Provisional (search, read only): the nodes of the source graph whose label or id contains `query` (ignoring case),
     * best first, with the containers above each and the box that shows it (also inside collapsed groups); at most
     * `limit` (default 20), only `nodeKinds` if given; `total` counts them all.
     */
    /**
     * Provisional (ADR 0023, R1): sets, unsets or clears properties of nodes and edges in the session's content, as one
     * change: `{set: {nodes: {id: {key: value}}, edges: {…}}, unset: {nodes: {id: [key]}}, clear, expectedContentRevision}`.
     * Kept beside the snapshot (never in it; layout never reads it); `details` answers the properties, `find` with `key`
     * searches one. Needs a resident session; a new import starts the content empty.
     */
    payload(change = {}) {
      if (!resident) return Promise.resolve({ok: false, error: 'payload needs a resident session'});
      return enqueue(() => call({op: 'payload', ...change}));
    },

    /**
     * Provisional (ADR 0039, step 1; needs an engine built with the cargo feature `query`): a write query (`CREATE`, `SET`,
     * `DELETE`/`DETACH DELETE`; `MERGE`, `REMOVE`, `FOREACH`, `RETURN` after a write and the rest are refused with their name)
     * as one change: `{ok, applied, change: {patch?, payload?}, counters, removed, sequence, ...}`. Without `apply: true` nothing
     * changes: the host commits `change` to its database and applies it with `change({...answer.change, expectedSequence:
     * answer.sequence})`; a stale sequence is refused. With `apply: true` the change is applied in the same call (one revision,
     * one change-log entry, all or nothing). See {@link QueryWriteInit}. A session that is not resident only answers the change.
     */
    queryWrite(text, {params, apply, expectedSequence, idPrefix, maxSteps, maxRows, maxWrites, layout, signal} = {}) {
      return enqueue(async () => {
        if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
        return call({op: 'queryWrite', snapshot, query: text, ...(params ? {params} : {}), ...(apply ? {apply: true} : {}),
          ...(expectedSequence !== undefined ? {expectedSequence} : {}), ...(idPrefix !== undefined ? {idPrefix} : {}),
          ...(maxSteps !== undefined ? {maxSteps} : {}), ...(maxRows !== undefined ? {maxRows} : {}),
          ...(maxWrites !== undefined ? {maxWrites} : {}), ...(layout ? {layout} : {})}, {signal});
      });
    },

    /**
     * Provisional (ADR 0023, R2): a change of structure and content as one group, all of it or nothing:
     * `{patch: {nodes, edges, removeNodes, removeEdges, changeNodes, changeEdges, memberships}, payload: {set, unset, clear}, expectedSequence}`.
     * The answer carries the group's `sequence` in the session's change log. Needs a resident session.
     */
    change(group = {}) {
      if (!resident) return Promise.resolve({ok: false, error: 'change needs a resident session'});
      return enqueue(() => call({op: 'change', ...group}));
    },

    /**
     * Provisional (#497, ADR 0041 step b2): the batch writer of a resident session. `begin({expectedRevision?})` opens a batch
     * (default: at this session's revision; `maxWrites` and `maxBytes` (#509, provisional) limit the batch: a `write` over a limit
     * answers `{ok: false, error: 'batchTooLarge', limit, max, wanted, writes, bytes}` and the batch stays as it was);
     * `write({patch?, payload?})` records writes (all or nothing, nothing is applied
     * yet); `commit({layout?})` applies the net change as one change (one revision, one change-log group) and answers
     * `batch: {committed, startRevision, revision, writes, net}`; `abort()` drops it; `properties(merge)` is the bulk property
     * patch (outside a batch). A commit against a revision other than the one begun at is refused with `stale: true` and the
     * batch stays open. The journal records a commit as one `change`. A batch does not survive a rebuild of the engine session
     * (recovery, eviction): the next `write`, `commit` or `abort` answers `lost: true` and nothing of it was applied.
     */
    batch: {
      begin: ({expectedRevision, maxWrites, maxBytes} = {}) => batchRun('begin', {...(expectedRevision !== undefined ? {expectedRevision} : {}),
        ...(maxWrites !== undefined ? {maxWrites} : {}), ...(maxBytes !== undefined ? {maxBytes} : {})}),
      write: ({patch, payload} = {}) => batchRun('write', {...(patch ? {patch} : {}), ...(payload ? {payload} : {})}),
      commit: ({layout, scene} = {}) => batchRun('commit', {...(layout ? {layout} : {}), ...(scene === false ? {scene: false} : {})}),
      abort: () => batchRun('abort'),
      properties: merge => batchRun('properties', {merge}),
    },

    /**
     * Provisional (#277): the patch from a new revision of the source graph to the session's, by id: `{ok, patch,
     * payload?, expressible, reasons, nodes, edges, memberships, properties, empty, applied}`. `payload` is the complete
     * new properties (`{nodes: {id: {key: value}}, edges}`), compared with the session's content (resident sessions only);
     * left out, the properties stay. With `apply: true` and an expressible change the patch and the payload are applied as
     * one change (the answer then carries the new `snapshot` state and `sequence`); otherwise nothing changes. A change
     * the patch cannot carry (ports, buses, constraints) is `expressible: false`: import the revision again.
     */
    diff(graph, {payload, apply = false, layout, revisionKey} = {}) {
      if (graph == null && (revisionKey === undefined || !resident)) return Promise.resolve({ok: false, error: 'diff needs a graph (or, in a resident session, the revisionKey held for the source graph)'});
      if (payload !== undefined && !resident) return Promise.resolve({ok: false, error: 'diff with a payload needs a resident session'});
      return enqueue(async () => {
        if (!snapshot && !resident) return {ok: false, error: 'Nothing imported yet.'};
        const request = {op: 'diff', ...(graph != null ? {graph} : {}), apply, ...(payload !== undefined ? {payload} : {}), ...(layout ? {layout} : {}),
          ...(revisionKey !== undefined ? {revisionKey} : {}),
          ...(snapshot ? {expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion} : {})};
        if (!resident) {
          const answer = await run({...request, snapshot});
          if (!answer.ok || !answer.applied) return answer;
          return {...answer, snapshot: answer.snapshot};
        }
        const answer = await engineRun(request);
        if (!answer.ok || !answer.applied || answer.revision === undefined) return answer;
        const state = {revision: answer.revision, layoutVersion: answer.layoutVersion, collapsedIds: answer.collapsedIds,
          ...pendingOf(answer)};
        if (answer.scene) scenes.set(state, answer.scene);
        const {scene: _scene, revision: _r, layoutVersion: _l, collapsedIds: _c, layoutPending: _p, layoutRevision: _lr,
          pendingPatches: _pp, ...rest} = answer;
        return {...rest, snapshot: state};
      });
    },

    /**
     * Provisional (ADR 0023, R2, read only): the change groups after `sequence` (`{sequence, changes}`), or `{resync: true}`
     * when some of them are no longer in the log (then take a new snapshot and the `content`).
     */
    async changesSince(sequence, options) {
      if (!resident) return {ok: false, error: 'changesSince needs a resident session'};
      return call(options && options.marks ? {op: 'changesSince', sequence, marks: true} : {op: 'changesSince', sequence});
    },

    /**
     * Provisional (ADR 0023, R7, read only): what the session holds, part by part, in estimated heap bytes (`parts`,
     * `total`, `perNode`); from the WASM engine also the module's live heap (`heapBytes`) and its linear memory
     * (`linearMemoryBytes`), which WebAssembly never gives back (only a new worker does).
     */
    async memory({recommendations} = {}) {
      if (!resident) return {ok: false, error: 'memory needs a resident session'};
      return call({op: 'memory', ...(recommendations === true ? {recommendations: true} : {})});
    },

    /**
     * Provisional (ADR 0054, S1): folds the chunked source of the session into a new base and publishes it as the next revision
     * with an empty delta (tombstones removed); no answer changes. Needs a resident session.
     */
    async fold(init = {}) {
      if (!resident) return {ok: false, error: 'fold needs a resident session'};
      return call({op: 'fold', ...(init.compact === true ? {compact: true} : {}), ...(init.expectedRevision !== undefined ? {expectedRevision: init.expectedRevision} : {})});
    },

    /**
     * Provisional (ADR 0024, C3, read only): the heap `request` will need at its peak, estimated before it runs, on the
     * session's current view (`{op, kind, target, bytes, parts, view, source, jobs, model}`), for admitting work by
     * memory: a calibrated estimate, not a guarantee. `request` is what the session would send (`{op: 'toggle', nodeId}`, `{op: 'import', graph, limit}`);
     * nothing changes. The engine estimates for its own target (`native64` or `wasm32`).
     */
    async estimate(request) {
      // An import without `limit` is estimated with the limit `import` defaults to (#380).
      if (request?.op === 'import' && request.limit === undefined && Array.isArray(request.graph?.nodes)) {
        request = {...request, limit: Math.min(request.graph.nodes.length, MAX_VIEW_LIMIT)};
      }
      if (resident) return engineRun({op: 'estimate', request});
      const needsView = !['import', 'overview'].includes(request?.op);
      if (needsView && !snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return run({op: 'estimate', request: needsView
        ? {...request, snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion}
        : request});
    },

    /**
     * Provisional (#912, read only): the memory of importing a graph, estimated from its counts before there is a graph:
     * `{nodes, edges?, columns?, lenses?, idBytes?}` answers `{ok, estimate: {residentBytes, peakBytes, residentBytesHigh,
     * peakBytesHigh, counts, model}}`. A fitted model with stated bounds (`benchmarks/results/memory-estimate-912-20261217.md`), not a
     * guarantee. Needs no session state: it works before the first import.
     */
    async estimateCounts(counts) {
      return resident ? engineRun({op: 'estimate', counts}) : run({op: 'estimate', counts});
    },

    /**
     * Provisional (ADR 0023, R7): gives parts back: `content` (all, or only `keys`), `changeLog` (a replica behind it then
     * resyncs), `columns`, `overview`. The snapshot stays; the answer is `memory` after it, with `released`.
     */
    release(parts, {keys} = {}) {
      if (!resident) return Promise.resolve({ok: false, error: 'release needs a resident session'});
      return enqueue(() => call({op: 'release', parts, ...(keys ? {keys} : {})}));
    },

    /**
     * Provisional (#588, ADR 0045 I1 and I3): the build buffer, a bulk load in batches. `begin({budget?: {bytes}})` opens it (only
     * these calls run until it is sealed or aborted); `append({seq, nodes?, edges?, payload?})` adds one batch (`seq` from 0 without
     * gaps; a repeated one is answered `build.duplicate`, a later one `sequenceGap`, one over the budget `tooLarge` with the buffer
     * unchanged); `seal({limit, options?, layout?})` makes the first revision, as `import` of the whole graph does (nodes and edges
     * in id order); `abort()` drops the buffer. A resident session only. A sealed session cannot be recovered (the batches are not
     * kept).
     */
    build: {
      begin: (init = {}) => buildRun('begin', init),
      append: batch => buildRun('append', batch),
      // Provisional (#913): a batch as the columns of the contract. A framed call (WASM `runFramed`, native `framed`) takes them as one
      // binary frame (`encodeColumnBatch`); an engine without one (the backend over HTTP) takes the same columns as JSON.
      appendColumns: async ({columns, ...batch}) => {
        const handle = await opened;
        return framedCall(handle)
          ? buildRun('append', {...batch, bytes: true}, undefined, encodeColumnBatch(columns))
          : buildRun('append', {...batch, columns});
      },
      abort: () => buildRun('abort'),
      // Provisional (#838): the counters of the open build, and the cap on all open builds of the process (`processBytes`: a number sets
      // it, null removes it, none reads it).
      status: () => buildRun('status'),
      limit: (init = {}) => buildRun('limit', init),
      // Provisional (#838, ADR 0045 I7): the open buffer as a file (`answer.file`, a `Uint8Array`), and a build that starts from such a file.
      // Both need an engine with a framed call (WASM `runFramed`, native `framed`); the backend over HTTP has none.
      checkpoint: (init = {}) => buildRun('checkpoint', init),
      resume: (file, init = {}) => buildRun('resume', {...init, bytes: true}, undefined, file),
      // The session is a new view only once the seal has succeeded: a refused seal leaves the buffer, the view and the changes
      // under way as they were.
      // The new view starts after the seal's own step: bumped inside it, the step would answer itself as stale.
      seal: async (init = {}) => {
        const answer = await buildRun('seal', init);
        if (answer.ok) { generation++; kept = []; }
        return answer;
      },
    },

    /**
     * Provisional (#592, ADR 0045 I2, read only): a page of the source graph's rows with content hashes (`exportRows`), or of the
     * rows that differ from `base` (`diffRows`), in id order; `next` is the cursor of the following page.
     */
    async exportRows(init = {}) {
      if (!resident) return {ok: false, error: 'exportRows needs a resident session'};
      return call({...clock(init), op: 'exportRows'});
    },
    async diffRows(init = {}) {
      if (!resident) return {ok: false, error: 'diffRows needs a resident session'};
      return call({...clock(init), op: 'diffRows'});
    },
    /**
     * Provisional (#588, ADR 0045 S2, read only): the rows of `diffRows` (pages joined) as `{change: {patch, payload}}`, the body of a
     * `change` that takes this session, the base the rows were made against, to the head. The host sends the change.
     */
    async rowsToChange(init) {
      if (!resident) return {ok: false, error: 'rowsToChange needs a resident session'};
      return call({...init, op: 'rowsToChange'});
    },

    /**
     * Provisional (ADR 0057, D1): keeps the revision the session stands at: answers `{ok, hold, revision, expiresMs, ...}`, or
     * `{ok: false, error: 'overBudget', ...}` when the budget has no room (`holdBudget`; the default has none). A read names the hold
     * (`exportRows({hold})`, `diffRows({base: {hold}})`); a recovered or restarted session answers it `gone`. The clock is this
     * host's (`nowMs`): a hold expires after a minute without a read that names it.
     */
    async hold(init = {}) {
      if (!resident) return {ok: false, error: 'hold needs a resident session'};
      return call({nowMs: Date.now(), ...init, op: 'hold'});
    },
    /** Provisional (ADR 0057, D1): ends a hold: `{ok: true, released: true}`, or `gone`. */
    async releaseHold(hold) {
      if (!resident) return {ok: false, error: 'release needs a resident session'};
      return call({nowMs: Date.now(), op: 'release', hold});
    },
    /** Provisional (ADR 0057, D1): how many revisions this session may hold, and the most bytes they may weigh. */
    async holdBudget({count, bytes} = {}) {
      if (!resident) return {ok: false, error: 'holdBudget needs a resident session'};
      return call({op: 'holdBudget', count, ...(bytes === undefined ? {} : {bytes})});
    },
    /** Provisional (#838, ADR 0045 I10, read only): see `session.d.ts`. */
    async lookup(init) {
      if (!resident) return {ok: false, error: 'lookup needs a resident session'};
      return call({...init, op: 'lookup'});
    },
    /** Provisional (#845, ADR 0058, first slice, read only): see `session.d.ts`. */
    async join(init) {
      if (!resident) return {ok: false, error: 'join needs a resident session'};
      return call({...init, op: 'join'});
    },
    async openIndex(file, init) {
      if (!resident) return {ok: false, error: 'openIndex needs a resident session'};
      return call({...init, op: 'openIndex', bytes: true}, {bytes: file});
    },
    async closeIndex(source) {
      if (!resident) return {ok: false, error: 'closeIndex needs a resident session'};
      return call({op: 'closeIndex', source});
    },
    async exportIndex() {
      if (!resident) return {ok: false, error: 'exportIndex needs a resident session'};
      await queue;
      return engineRun({op: 'exportIndex'});
    },

    /** Provisional (ADR 0023, R2, read only): the whole content and the log's sequence, for a replica that resyncs. */
    async content(options = {}) {
      if (!resident) return {ok: false, error: 'content needs a resident session'};
      return call({...options, op: 'content'});
    },

    /**
     * Provisional (read only): a look into the collapsed container `nodeId` without opening it: its contents laid out on
     * their own as a small scene (the containers inside collapsed, at most `limit` direct children, default 50), and per
     * child shown the edges that cross the container's border (`external`).
     */
    async peek(nodeId, {limit} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'peek', snapshot, nodeId, ...(limit !== undefined ? {limit} : {})});
    },

    /**
     * Provisional (#353, for `find`, `details`, `neighbourhood`, `trace` and `query`): `maxSteps` bounds the work of the call in deterministic
     * steps (`find`: nodes looked at; `details`: nodes below the node and edges a line is checked for; `neighbourhood`: edge ends
     * of the levels expanded; `query`: see there); beyond it the call fails (`{ok: false, error: '... stopped after N steps (the
     * work budget is M)'}`), or with `overBudget: 'answer'` answers what the budget allowed and `truncated: true` (`false`
     * when it was enough), the same for a given budget. `signal` (an `AbortSignal`) cancels the call: it answers
     * `{ok: false, cancelled: true, error: 'cancelled'}` and the session is as it was. See `call` for what each engine does.
     */
    async find(query, {limit, nodeKinds, key, maxSteps, overBudget, signal, maxDemand, maxDemandIds, round} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'find', snapshot, query, ...(limit !== undefined ? {limit} : {}), ...(nodeKinds ? {nodeKinds} : {}),
        ...(key ? {key} : {}), ...budgetOf({maxSteps, overBudget}), ...demandOf({maxDemand, maxDemandIds, round})}, {signal});
    },

    /**
     * Provisional (ADR 0021, M5b; read only, needs an engine built with the cargo feature `query`): an openCypher query over
     * the session's source graph and its content (`payload`): `{ok, columns, rows, rowCount, nodes, edges, graph, ...}`.
     * Nodes and edges in `rows` are `{node: id}` and `{edge: id}`; `nodes` and `edges` list the ids once each. `params`
     * are the `$name` values; `maxSteps`, `maxRows` and `maxHops` lower or raise the execution limits, and `overBudget: 'answer'` (provisional, #351) answers with the rows found so far and `truncated: true` where a limit runs out in an expansion (the query is then bounded by three times `maxSteps`; see `QueryInit`); with `view: true`
     * the answer also has `shown`, the box that shows each node and the line that carries each edge. A failure is
     * `{ok: false, error: 'query <class>: ...'}` with the class `syntax`, `unsupported`, `runtime` or `limit`. A query
     * sees the source graph the engine kept (for a bounded import the selection; `graph` gives its size).
     *
     * Provisional (#278): on a session that loads properties on demand (`payload({loaded: {}})`), a query that reads a
     * property that is not loaded answers `{ok: false, demand: {columns, rows, round}, error}` instead of reading null; the
     * host loads and asks again with `round: demand.round` (`createSourceCache(...).query` does it). A demand larger than
     * `maxDemand` cells (default 100 000) answers `{ok: false, error, demandSize, maxDemand}`; a column demand lists ids up
     * to `maxDemandIds` (default 256) and names kinds beyond.
     *
     * Provisional (ADR 0044, stage 8a): on a scope session (`openScope`), `demand: {structure: true}` makes a query that reads the
     * edges of a stub answer `{ok: false, error: 'demand', demand: {blocks, round}, demandSize, steps}`: the adjacency blocks it
     * needs. The host loads them and asks again with all blocks (`blocks`), `round: demand.round` and the session's
     * `storeRevision`; a run that reads no stub answers, with `completeness`. The blocks are for that request only.
     */
    async query(text, {params, view, maxSteps, maxRows, maxHops, overBudget, plan, explain, signal, maxDemand, maxDemandIds, round, demand, blocks, storeRevision, continued} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'query', snapshot, query: text, ...(params ? {params} : {}), ...(view ? {view: true} : {}),
        ...(demand ? {demand} : {}), ...(continued ? {continued} : {}), ...(blocks ? {blocks} : {}), ...(storeRevision !== undefined ? {storeRevision} : {}),
        ...(maxSteps !== undefined ? {maxSteps} : {}), ...(maxRows !== undefined ? {maxRows} : {}),
        ...(maxHops !== undefined ? {maxHops} : {}), ...(overBudget !== undefined ? {overBudget} : {}),
        ...(plan ? {plan: true} : {}), ...(explain ? {explain: true} : {}), ...demandOf({maxDemand, maxDemandIds, round})}, {signal});
    },

    /**
     * Provisional (view details, read only): what the engine knows about a node (`{nodeId}`) or an edge (`{edgeId}`, a
     * drawn line or an edge of the source graph): the containers above a node and the box that shows it, what a collapsed
     * box holds, the edges a line stands for in either direction (at most `limit` ids each, counts complete).
     */
    async details(target, {limit, maxSteps, overBudget, signal, maxDemand, maxDemandIds, round} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'details', snapshot, ...target, ...(limit !== undefined ? {limit} : {}),
        ...budgetOf({maxSteps, overBudget}), ...demandOf({maxDemand, maxDemandIds, round})}, {signal});
    },

    /**
     * Provisional (#448, ADR 0043): opens a partial-graph scope as this session's graph (a resident session). `scope` is
     * `{kind: 'neighbourhood', anchors, hops, direction?, edgeTypes?}`; `blocks` are the adjacency blocks the host loaded
     * (with `revision`, the store's revision, and `round`, from the last demand). While blocks are missing the answer is
     * `{ok: false, error: 'demand', demand}` and the session is unchanged; `openScopeWith` runs that loop.
     */
    openScope,

    /**
     * Provisional (#448): `openScope` with the demand loop run against `loadBlocks(demand, {round, revision})`, which answers
     * the blocks (a list, or `{ok, blocks}` as the `referenceBlocks` operation does). At most `maxRounds` rounds (default 20;
     * a scope of `h` hops needs `h + 1`), then `{ok: false, error: 'demandRounds'}`.
     */
    openScopeWith(scope, loadBlocks, init = {}) {
      return driveScope(round => openScope(scope, {...init, ...round}), loadBlocks, init);
    },

    /**
     * Provisional (#448): grows the scope of this session (`expandScope`): `{at?, hops?, moreHops?, direction?, edgeTypes?,
     * layout?}`. The new members come through the patch path (`layout: 'fresh'`: a new layout of the larger scope). A demand
     * names only nodes that are not members yet; `expandScopeWith` runs the loop.
     */
    expandScope,

    /**
     * Provisional (#618, ADR 0043 step 6): takes members of the scope back to stubs, on the host's say: `{keep: [ids]}` (everything
     * that is not in the declared scope, in `keep` or an ancestor of those goes) or `{drop: [ids]}` (exactly those; a member of the
     * declared scope is refused as `pinned`). Ids that are no members are listed as `absent`; nothing to evict answers
     * `{changed: false, evicted: []}`. The change is one revision; the answer carries `evicted`, and `budget` and `scopeSize` of a
     * scope opened with a `budget`. `init.storeRevision` is the revision the host knows to be current.
     */
    evictScope,

    /**
     * Provisional (#585): brings the scope of this session to a newer store revision by diff (`refreshScope`): `storeRevision`
     * is the revision the blocks were read at; `options`: `{layout?, options?, scene?}`. The declared scope is demanded again at
     * the new revision and the difference is applied as one change (the expansions and evictions are forgotten); the change log
     * is cleared, so a replica resyncs. A refusal changes nothing; `refreshScopeWith` runs the demand loop.
     */
    refreshScope,

    /** Provisional (#585): `refreshScope` with the demand loop run against `loadBlocks`, as `openScopeWith`. */
    refreshScopeWith(storeRevision, options, loadBlocks, init = {}) {
      // The store revision is the argument: an `init.revision` neither reaches the loader nor the request.
      const {revision: _ignored, ...rest} = init;
      return driveScope(round => refreshScope(storeRevision, options, {...rest, ...round}), loadBlocks, {...rest, revision: storeRevision});
    },

    /** Provisional (#448): `expandScope` with the demand loop run against `loadBlocks`, as `openScopeWith`. */
    expandScopeWith(options, loadBlocks, init = {}) {
      return driveScope(round => expandScope(options, {...init, ...round}), loadBlocks, init);
    },

    async neighbourhood(nodeId, {hops, direction, edgeKinds, maxSteps, overBudget, signal} = {}) {
      if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
      return call({op: 'neighbourhood', snapshot, ...(Array.isArray(nodeId) ? {nodeIds: nodeId} : {nodeId}),
        ...(hops !== undefined ? {hops} : {}), ...(direction ? {direction} : {}), ...(edgeKinds ? {edgeKinds} : {}),
        ...budgetOf({maxSteps, overBudget})}, {signal});
    },

    /**
     * Provisional: changes the graph without a new import: `{nodes, edges, removeNodes, removeEdges, changeNodes,
     * changeEdges}`. Order: changes, removals, additions. A removed node takes what it holds and its edges along;
     * `changeNodes` (`{id, kind?, label?, shape?, parentId?}`, `parentId: null` moves to the top) and `changeEdges`
     * (`{id, kind?, weight?, source?, target?}`, `weight: null` clears the weight) change in place: the id, the place in the
     * list, the subtree, the ports and the view state stay (#292). The view keeps its state; with a level of detail,
     * communities or groups it is laid out as a toggle lays it out, otherwise again from where it was.
     */
    patch(patch, {layout, recommendations} = {}) {
      if (layout === 'defer' && !resident) return Promise.resolve({ok: false, error: 'a deferred layout needs a resident session'});
      return change({op: 'patch', patch, ...(layout ? {layout} : {}), ...(recommendations === true ? {recommendations: true} : {})});
    },

    /**
     * Provisional (#294): makes the layout that deferred changes left pending (`patch(…, {layout: 'defer'})`, `change` and
     * `diff` with `layout: 'defer'`, or `layoutMode('onDemand')`), once for all of them. The state then has no
     * `layoutPending`, the next `layoutVersion` and the scene (`scene()` gives it). With `compute: false` only the state:
     * `{ok, snapshot, layoutPending}`, the drawing stays the earlier one. Needs a resident session.
     */
    layout({compute = true} = {}) {
      if (!resident) return Promise.resolve({ok: false, error: 'layout needs a resident session'});
      return enqueue(async () => {
        if (!snapshot) return {ok: false, error: 'Nothing imported yet.'};
        const answer = await call({op: 'layout', ...(compute ? {} : {compute: false}),
          expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
        return answer.ok ? {...answer, layoutPending: answer.snapshot?.layoutPending === true} : answer;
      });
    },

    /**
     * Provisional (#294): the engine's session mode: `'onDemand'` makes every patch defer its layout unless it says
     * `layout: 'now'`; `'immediate'` (the default) lays out per patch. Needs a resident session.
     */
    layoutMode(mode) {
      if (!resident) return Promise.resolve({ok: false, error: 'layoutMode needs a resident session'});
      return enqueue(() => engineRun({op: 'layoutMode', mode}));
    },

    /**
     * Provisional (#344, item 7): builds the property indexes of these node keys now (in the order given) instead of at the
     * first query that uses them; `[]` clears the setting and frees them; without `keys` it only reports `{keys, kept}`. An entry is a key or `{on: 'nodes', key}`. Answers and step counts
     * of every query stay byte-identical, only the time of the work changes. The setting stays with the session across imports and
     * loads, and across a recovery; after an import or a load, and a bulk load by `payload`, call it again to build what the content
     * has now (a payload alone builds nothing). Needs a resident session and the
     * engine's query feature.
     */
    index(keys) {
      if (!resident) return Promise.resolve({ok: false, error: 'index needs a resident session'});
      return enqueue(() => call({op: 'index', ...(keys === undefined ? {} : {keys})}));
    },

    /**
     * Provisional (#354): the host's key for the content of the session's source graph. With a `key` the engine records it for
     * the source graph as it is now; the answer is `{ok, revisionKey}`, the key held now (`null` when none is, or the source graph
     * changed since). A `diff` with `revisionKey` and no graph is answered without reading or comparing a graph when the held
     * key is that one, and refused (`REVISION_KEY_UNKNOWN`'s text) otherwise. A resident session only.
     */
    revisionKey(key) {
      if (!resident) return Promise.resolve({ok: false, error: 'revisionKey needs a resident session'});
      return enqueue(() => engineRun({op: 'revisionKey', ...(key !== undefined ? {set: key} : {})}));
    },

    /**
     * Provisional (drag API): pins `nodeId` at `position` (in its parent's frame, as `toReactFlow` gives `position`), or
     * where it is now; the layout keeps it there.
     */
    pin(nodeId, position) { return change({op: 'pin', nodeId, ...(position ? {position} : {})}); },

    /** Provisional (drag API): releases the pin of `nodeId`; the layout may move it again. */
    unpin(nodeId) { return change({op: 'pin', nodeId, unpin: true}); },

    /**
     * Provisional (drag API): starts moving leaf `nodeId` to `position` (in its parent's frame). `others` maps further
     * nodes moved with it (a selection) to their positions; the set is fixed for the gesture. Returns a handle:
     * `move(position, others?)` sends a newer position (positions that arrive while one is computed replace each other, so
     * only the newest is sent); `drop({release, settle})` applies the last position and ends the gesture, keeping the node
     * pinned there (or releasing the pin with `release`), then with `settle` lets force-directed areas settle; `cancel()`
     * puts the node back. Every applied step changes the session's snapshot (`onChange`), so a host redraws from
     * `scene()`. Other changes wait until the gesture ends.
     */
    drag(nodeId, position, {others = {}} = {}) {
      const id = `drag-${++dragCounter}`;
      let seq = 0, pending = null, inFlight = null, ended = false, refused = null;
      const stats = {sent: 0, coalesced: 0, applied: 0};
      const step = (phase, at, release = false) => {
        seq += 1;
        stats.sent += 1;
        return enqueue(() => send({op: 'move', gestureId: id, seq, phase, node: nodeId, position: at, release,
          ...(Object.keys(others).length ? {others} : {})})).then(answer => {
          if (answer.ok) stats.applied += 1; else refused ??= answer;
          return answer;
        });
      };
      // One step at a time; the newest pending position goes next.
      const pump = () => {
        if (inFlight || !pending || refused) return inFlight;
        const at = pending;
        pending = null;
        inFlight = step('update', at).finally(() => { inFlight = null; pump(); });
        return inFlight;
      };
      const begun = step('begin', position);
      const end = async (phase, release, settle) => {
        if (ended) return {ok: false, error: 'The gesture has ended.'};
        ended = true;
        await begun;
        while (inFlight) await inFlight;
        if (phase === 'cancel') pending = null;
        if (pending && !refused) { const at = pending; pending = null; await step('update', at); }
        if (refused) return refused;
        const answer = await step(phase, null, release);
        if (answer.ok && settle) return change({op: 'settle'});
        return answer;
      };
      return {
        /** The node being moved. */
        node: nodeId,
        /** Whether the gesture still takes positions. */
        get active() { return !ended && !refused; },
        /** Steps sent, positions replaced by newer ones before they were sent, and steps applied. */
        get stats() { return {...stats}; },
        /** The answer of the first step (the engine's view after the node was picked up). */
        begun,
        move(at, moved) {
          if (ended || refused) return Promise.resolve(refused ?? {ok: false, error: 'The gesture has ended.'});
          if (pending) stats.coalesced += 1;
          pending = at;
          if (moved) others = moved;
          return begun.then(() => pump() ?? {ok: true, unchanged: true});
        },
        drop({release = false, settle = false} = {}) { return end('finish', release, settle); },
        cancel() { return end('cancel', false, false); },
      };
    },

    /** Provisional: opens the groups that hold `nodeIds`; with `partial` (default) only as far as needed. */
    reveal(nodeIds, {partial = true} = {}) { return change({op: 'reveal', nodeIds, partial}); },

    /**
     * Provisional: hides nodes by kind or id (each with what it holds) and edges by kind, keeping the place of the rest;
     * with `compact: true` the view is laid out again without them, so the rest closes up. `hide` replaces what was hidden
     * before; `{}` shows everything again.
     */
    filter(hide = {}) { return change({op: 'filter', hide}); },

    /** The scene (drawing) of the current snapshot, computed once per snapshot. */
    async scene({fields} = {}) {
      const current = snapshot;
      if (!current) throw Error('Nothing imported yet.');
      // A pending layout is made first (the state the host holds then moves on): never the scene of an older drawing.
      if (current.layoutPending) {
        const laid = await this.layout();
        if (!laid.ok) throw Error(laid.error);
        return this.scene({fields});
      }
      // Display fields (ADR 0049 section 3) depend on what is loaded: asked every time, never cached.
      if (fields) {
        const answer = await call({op: 'scene', snapshot: current, fields});
        if (!answer.ok) throw Error(answer.error);
        return answer.scene;
      }
      const known = scenes.get(current);
      if (known) return known;
      const answer = await call({op: 'scene', snapshot: current});
      if (!answer.ok) throw Error(answer.error);
      scenes.set(current, answer.scene);
      return answer.scene;
    },

    /**
     * Provisional (ADR 0049 section 3): the scene with display `fields` together with the engine's demand for the keys it marks
     * missing (`{scene, demand?, demandSize?, maxDemand?}`; over `maxDemand` only the sizes); `round` is the round of the demand answered. Asked afresh every time.
     */
    async sceneWithDemand({fields, round} = {}) {
      const current = snapshot;
      if (!current) throw Error('Nothing imported yet.');
      if (current.layoutPending) {
        const laid = await this.layout();
        if (!laid.ok) throw Error(laid.error);
        return this.sceneWithDemand({fields, round});
      }
      const answer = await call({op: 'scene', snapshot: current, ...(fields ? {fields} : {}), ...(round !== undefined ? {round} : {})});
      if (!answer.ok) throw Error(answer.error);
      return {scene: answer.scene, ...(answer.demand ? {demand: answer.demand} : {}), ...(answer.demandSize !== undefined ? {demandSize: answer.demandSize} : {}),
        ...(answer.maxDemand !== undefined ? {maxDemand: answer.maxDemand} : {})};
    },

    /**
     * Provisional (ADR 0019, step 4): the scene of the current snapshot as columns (`SceneColumns`): id tables and typed
     * arrays for bounds, parents, flags and route points. In a resident WASM session called directly, the arrays are
     * views into the engine's memory (no copy), valid until the next request to the session; through a worker they are
     * copies transferred once; for a backend or a session that sends the snapshot they are built from the scene. The
     * content is the same in every case.
     */
    async columns() {
      if (!snapshot) throw Error('Nothing imported yet.');
      if (snapshot.layoutPending) {
        const laid = await this.layout();
        if (!laid.ok) throw Error(laid.error);
      }
      if (resident) {
        await queue;
        if (typeof (await opened).columns === 'function') return withHandle(kept => kept.columns());
      }
      return columnsOfScene(await this.scene());
    },

    /**
     * The whole snapshot: the current one, or with `resident` the one the engine keeps (for saving or hand-over). A resident
     * session always asks the engine; `null` only when the session has no graph yet (nothing imported or loaded).
     */
    async exportSnapshot() {
      if (!resident) return snapshot;
      // A resident session asks the engine whatever the client holds (#319): an import that answered only the state, or a
      // `load` that took a snapshot over, leaves nothing here to judge by. Only a session without a view gives null.
      await queue;
      const answer = adopt(await engineRun({op: 'export'}));
      if (!answer.ok) {
        if (!snapshot && NO_VIEW.test(answer.error ?? '')) return null;
        throw Error(answer.error);
      }
      return answer.snapshot;
    },

    /**
     * Provisional (#827): the snapshot as an `ARQB` file (ADR 0046) with the session's content: `{ok, file, layoutPending?, digest?}`,
     * `file` a `Uint8Array`. `layout: 'pending'` leaves a pending first layout pending (the file holds the source graph and the state, no
     * drawing; `layoutPending: true` and the source graph's `digest` say so): the session that loads it lays out on its first use.
     * Any other pending layout is made first, as for `exportSnapshot`. A resident session on an engine with a framed call only.
     */
    async exportBinary({layout, content = true, lenses, overviews, chunkBytes} = {}) {
      if (!resident) return {ok: false, error: 'exportBinary needs a resident session'};
      await queue;
      if (chunkBytes !== undefined) {
        if (!Number.isSafeInteger(chunkBytes) || chunkBytes < 1) throw TypeError('chunkBytes is a whole number of at least 1');
        // Provisional (#1133): the file as chunks, read from the engine one at a time (it is never held whole). Not recovered: a
        // session the engine lost answers as it does.
        const handle = await opened;
        if (typeof handle.exportChunks !== 'function') return {ok: false, error: 'The engine has no streamed export (exportChunks): export the file as one buffer'};
        const request = {op: 'export', format: 'binary', ...(content ? {content: true} : {}), ...(layout ? {layout} : {}), ...(lenses ? {lenses} : {}), ...(overviews ? {overviews} : {})};
        const {answer, chunks, close} = await handle.exportChunks(request, {chunkBytes});
        const {bytes: _bytes, ...rest} = adopt(answer);
        if (!rest.ok || !chunks) return {...rest, ok: false, error: rest.error ?? 'The engine gave no chunks'};
        return {...rest, chunks: (async function* () { yield* chunks; })(), close};
      }
      return adopt(await engineRun({op: 'export', format: 'binary', ...(content ? {content: true} : {}), ...(layout ? {layout} : {}), ...(lenses ? {lenses} : {}), ...(overviews ? {overviews} : {})}));
    },

    /**
     * Provisional (#827): starts the session on a snapshot file (what `exportBinary` gave): as `restore` for the whole snapshot of a
     * JSON export, but the file's content and change-log number come with it (`sequence` overrides). With `recovery` the file is kept in memory as the base of a recovery (until a checkpoint replaces it). A resident session on an engine with a framed call only.
     */
    async restoreBinary(file, {sequence} = {}) {
      if (!resident) return {ok: false, error: 'restoreBinary needs a resident session'};
      // Provisional (#1133): `file` may be an iterable of `Uint8Array` chunks (sync or async), fed to the engine as they come. With
      // `recovery` the base of a recovery is the whole file, so the chunks are gathered into one first.
      if (!(file instanceof Uint8Array) && recovers) file = await gather(file);
      generation++;
      queue = indexInit;
      kept = [];
      return enqueue(() => takeOver({op: 'load', bytes: true, scene: false, ...(sequence !== undefined ? {sequence} : {})}, file));
    },

    /** Whether the snapshot stays in the engine (see `createSession`). */
    get resident() { return resident; },

    /**
     * Provisional (#250, ADR 0023 S2): takes the recovery checkpoint now (after the changes queued before it): the engine's
     * state as a lean snapshot when this side holds the source graph, the content and the change log's number, and the
     * journal starts empty. `{ok, lean, ms}`; `{ok: true, skipped: 'layoutPending'}` while a deferred layout is pending
     * (a checkpoint would make it: call `layout()` first if that is wanted). Needs `recovery`.
     */
    checkpoint() {
      if (!recovers) return Promise.resolve({ok: false, error: 'checkpoint needs the recovery option'});
      const mine = generation;
      const result = queue.then(() => takeCheckpoint(mine));
      queue = result.then(r => { if (r.ok && !r.skipped) rec.lastCheckpoint = r; }, () => {});
      return result;
    },

    /** Provisional (#250): resolves when the changes queued so far and the checkpoints taken after them are done. */
    settled() { return queue.then(() => undefined); },

    /**
     * Provisional (#250): a cheap request that finds out whether the engine still has the session, recovering it if not
     * (the first request after an eviction would do the same, transparently). `{ok, recovered}`;
     * `{ok: false, evicted: true, recoveryFailed: true, error}` when it could not be recovered.
     * Cost (#824): one `changesSince` of a change the log cannot have, answered from the log's counter in O(1) (the engine does not make the
     * flat source graph for it, and nothing is scanned), after a write as before; a lost session is found by it.
     */
    async ping() {
      if (!resident) return {ok: false, error: 'ping needs a resident session'};
      const before = rec.recoveries;
      // The cheapest request that answers from the session itself: a change number the log cannot have (refused, nothing computed).
      const answer = await engineRun({op: 'changesSince', sequence: Number.MAX_SAFE_INTEGER});
      // Whatever the engine answers besides "unknown session" (here a refusal, or an older engine's) means it has the session.
      if (answer.recoveryFailed || isUnknown(answer)) return answer;
      return {ok: true, recovered: rec.recoveries > before};
    },

    /**
     * Provisional (#250, read only): what recovery keeps and has done: `{enabled, base: 'import' | 'checkpoint' | null,
     * journal, journalBytes, checkpoints, recoveries, last, lastCheckpoint, failed}`.
     */
    get recovery() {
      return {enabled: recovers, base: rec.base?.kind ?? null, journal: rec.journal.length, journalBytes: rec.bytes,
        replayMs: Math.round(rec.baseMs + rec.journalMs), checkpoints: rec.checkpoints, recoveries: rec.recoveries,
        last: rec.last, lastCheckpoint: rec.lastCheckpoint, failed: rec.failed, unreplayable: rec.unreplayable};
    },

    /**
     * Provisional (ADR 0023, R7): moves a resident session to another engine (`newEngine`, typically a new worker), so that
     * the old one can be ended and its memory comes back: WebAssembly never shrinks its linear memory, a new worker starts
     * small. The snapshot, the content (with its revision) and the change log's number move; the log's groups do not, so
     * a replica behind that number resyncs. The engines give identical results, so the view does not change. Runs after
     * the changes queued before it; on a refusal the session stays on the old engine. The host ends the old worker after.
     */
    recycle(newEngine) {
      if (!resident) return Promise.resolve({ok: false, error: 'recycle needs a resident session'});
      if (typeof newEngine?.openSession !== 'function') {
        return Promise.resolve({ok: false, error: 'recycle needs an engine with resident sessions'});
      }
      return enqueue(async () => {
        const exported = await engineRun({op: 'export'});
        if (!exported.ok) return exported;
        const content = await engineRun({op: 'content'});
        if (!content.ok) return content;
        const fresh = await openOn(newEngine);
        // No scene in the answer: the host has it already, and writing it would grow the new engine's memory.
        const loaded = await fresh.run({op: 'load', scene: false, snapshot: exported.snapshot, sequence: content.sequence,
          content: {contentRevision: content.contentRevision, nodes: content.nodes, edges: content.edges,
            ...(content.loaded ? {loaded: content.loaded} : {})}});
        if (!loaded.ok) {
          await fresh.close?.();
          return loaded;
        }
        await (await opened).close?.();
        run = newEngine;
        opened = Promise.resolve(fresh);
        return {ok: true, unchanged: true, sequence: content.sequence, contentRevision: content.contentRevision};
      });
    },

    /** Ends a resident session in the engine (frees its snapshot). The session object is not usable afterwards. */
    async close() {
      generation++;
      snapshot = null;
      rec.base = null;
      rec.journal = [];
      if (resident) await (await opened).close();
    },
  };
}

// A request whose `start` positions are typed arrays, with plain arrays instead (JSON has no typed arrays).
const plain = request => {
  const start = request.start;
  if (!start || !['x', 'y', 'r'].some(k => ArrayBuffer.isView(start[k]))) return request;
  const fixed = {...start};
  for (const k of ['x', 'y', 'r']) if (ArrayBuffer.isView(fixed[k])) fixed[k] = Array.from(fixed[k]);
  return {...request, start: fixed};
};

// An overview's places by node id, as `start.nodes` takes them, each with its parent's id.
const placesOf = o => Object.fromEntries(Array.from(o.ids, (id, i) => [id,
  {x: o.x[i], y: o.y[i], r: o.r[i], ...(o.parent[i] >= 0 ? {parent: o.ids[o.parent[i]]} : {})}]));

// Positions by index (`start.x`, `y`, `r`) as places by id, for the clusters of the overview `o` they were given for: the
// ids and parents are its own. Refused with the engine's error where the lengths do not fit (#241).
function placesAtIndex(o, start) {
  for (const k of ['x', 'y', 'r']) {
    if (start[k] === undefined || start[k] === null) return {error: `Overview start needs ${k}`};
    if (start[k].length !== o.ids.length) {
      return {error: `Overview start ${k} has ${start[k].length} values for ${o.ids.length} nodes; it must come from the same graph`};
    }
  }
  return {nodes: Object.fromEntries(Array.from(o.ids, (id, i) => [id,
    {x: start.x[i], y: start.y[i], r: start.r[i], ...(o.parent[i] >= 0 ? {parent: o.ids[o.parent[i]]} : {})}]))};
}

// The options the overview's clusters depend on; a continuation needs the same ones (as the engine's session checks).
// Defaults as the engine's (`communities` 120, `communityAlgorithm` louvain, `communityResolution` 1, `satellites` 0); `groups`, `hubs` and `compressGroups` compared as given; `containment` (#530; absent is the default lens, `{split: 120}`, and differs from `false`) and `referenceEdges` (#464) only when set.
// A `lens` (ADR 0034) brings its groups and options, from the request's `lenses` or those registered before (`lenses`).
const clustersOf = (options, lens, lenses) => {
  const def = lens ? lenses?.[lens] : null;
  const cut = groups => def?.depth == null || !groups ? groups : Object.fromEntries(Object.entries(groups).map(([id, path]) => [id, path.slice(0, def.depth)]));
  const o = def ? {...def.options, ...options, groups: cut(def.groups ?? def.options?.groups) ?? options?.groups} : options;
  return JSON.stringify([o?.communities ?? 120, o?.communityAlgorithm ?? 'louvain', o?.communityResolution ?? 1, o?.satellites ?? 0, o?.groups ?? null, o?.hubs ?? null, o?.compressGroups ?? false, ...(o?.containment !== undefined && o.containment !== null ? [o.containment === true ? {} : o.containment] : []), ...(o?.referenceEdges === 'attributed' ? ['attributed'] : [])]);
};

/**
 * Provisional (ADR 0019 for the overview): an overview of one graph, laid out again as the host asks, with the graph kept
 * in the engine where it can keep a session (`run.openSession`). `open(graph, request)` lays out a graph; `layOut(request)`
 * lays it out again (other options, `radii`, `intent`, `configSet`); a `start` without positions (`{settle}` or `{}`)
 * continues from the last overview, and `{nodes}` (places by node id) from those places, also on a new graph (`open`).
 * `{carry: true}` (#239) continues by id from the last overview, and nodes whose container changed (other `groups`)
 * start from their earlier places.
 * Without a resident session the graph and the last positions stay here and are sent
 * along; the answers are the same. A new `open` overtakes what is still under way (`{ok: false, stale: true}`).
 */
/**
 * Provisional (#490): an overview in pictures. `layOut(request)` answers one overview request (an overview session's `layOut`, a lens
 * view's `overview`, anything with that shape). The first picture is the request with `nodeBudget: budgets[0]`; each further one
 * continues the last by id (`start: {carry: true}`) with the next budget, and `refines` names the layout version of the picture before it,
 * so the engine refuses a refinement of a picture another overview has replaced (`stale: true`); the last picture has no budget and is
 * the whole overview. A budget that shows everything ends it early. `onPicture(answer, {step, final, shown, total})` is called with every
 * accepted picture; `isCurrent()` (default: always) lets the host drop the remaining steps, which then answer `{ok: false, stale: true}`.
 * Resolves with the last answer (the first refused one on a failure).
 */
export async function overviewProgressively(layOut, request = {}, {budgets = [2000], onPicture, isCurrent = () => true, versioned = true} = {}) {
  let version, last = null;
  const steps = [...budgets, null];
  for (let step = 0; step < steps.length; step++) {
    if (!isCurrent()) return {ok: false, stale: true, error: 'Another overview overtook this refinement.'};
    const budget = steps[step];
    const {nodeBudget: _own, expand, refines: _refines, ...rest} = request;
    const asked = {...rest};
    if (budget !== null) {
      asked.nodeBudget = budget;
      if (expand) asked.expand = expand;
    }
    if (step > 0) {
      asked.start = {...(request.start ?? {}), carry: true};
      if (versioned && version !== undefined) asked.refines = version;
    }
    const answer = await layOut(asked);
    if (!answer.ok) return answer;
    // A picture that comes back after a newer request was asked for is dropped, not shown.
    if (!isCurrent()) return {ok: false, stale: true, error: 'Another overview overtook this picture.'};
    last = answer;
    version = answer.overview?.version;
    const cut = answer.overview?.cut;
    const complete = budget === null || !cut || (cut.collapsed.length === 0 && cut.rest === undefined);
    onPicture?.(answer, {step, final: complete, shown: cut?.shown ?? answer.overview?.ids?.length, total: cut?.total ?? answer.overview?.ids?.length});
    if (complete) break;
  }
  return last;
}

export function createOverviewSession(run, {resident: wanted = 'auto', columns = false} = {}) {
  if (wanted === true && !run.openSession) throw Error('This engine has no resident sessions');
  const resident = wanted === true || (wanted === 'auto' && typeof run.openSession === 'function');
  const opened = resident ? Promise.resolve(run.openSession()) : null;
  // `graph` is kept here only without a resident session; `started`: an `open` was asked for (it may still run).
  let graph = null, started = false, last = null, clusters = null, generation = 0, queue = Promise.resolve();
  // Whether the last overview's clusters are those of places by id: an engine given the graph again would cluster it
  // anew, so a continuation of it is sent by id too.
  let byPlaces = false;
  // The lenses (name → groups) the last request that gave `lenses` registered; the engine's session keeps them too.
  let lenses = null;
  // Provisional (#490): the pictures asked for so far; a progressive overview stops when a newer one (or any later `layOut` by
  // the host through them) was asked.
  let pictures = 0;
  const clustersAsked = request => clustersOf(request.options, request.lens, request.lenses ?? lenses);

  const send = async given => {
    // The registered lenses go along with every request that names a lens: an engine that forgot its session (a release
    // of the overview, a restart) is told again, so resident and sent-along sessions behave the same.
    // `refines` (#490) is checked by a session in the engine; an engine given the graph with every request has none, and the
    // generation below rejects the stale one.
    const {refines: _refines, ...unversioned} = given;
    const sent0 = resident ? given : unversioned;
    const lensed = sent0.lens && !sent0.lenses && lenses ? {...sent0, lenses} : sent0;
    // A focus continues from the last overview by id, as the engine's session does.
    const request = lensed.focus && !lensed.start ? {...lensed, start: {carry: true}} : lensed;
    if (resident) {
      // On the graph the engine has, only what moves comes back (`positionsOnly`) while the clusters stay; it is put
      // together with the last overview here, so every answer is a whole overview.
      const asked = !request.graph && last ? {...request, positionsOnly: true} : request;
      const kept = await opened;
      // With `columns` the numbers come back as typed arrays (views are copied: `last` outlives the next request); a
      // `start` a host built from them is sent as plain arrays.
      if (columns && typeof kept.overview !== 'function') return {ok: false, error: 'This engine has no columnar overview'};
      const answer = await (columns ? kept.overview(plain(asked), {copy: true}) : kept.run(asked));
      if (answer.ok && answer.overview?.positionsOnly) {
        const {positionsOnly: _moved, ...moved} = answer.overview;
        // What became of places by id, the work report (`workBudget`) and the fill report (`start.fill`) belong to the answer
        // that was asked with them.
        // and so does the movement of a carried switch (`start.carry`).
        const {continuation: _earlier, work: _work, fill: _fill, movement: _movement, focusHeld: _held, focusDisplacement: _displaced, ...kept} = last;
        return {...answer, overview: {...kept, ...moved}};
      }
      return answer;
    }
    const sent = {...request, graph: request.graph ?? graph};
    const start = request.start;
    if (start && start.x === undefined && start.nodes === undefined) {
      // `carry` (#239): continue by id from the last overview, also after the groups or the graph changed.
      if (start.carry) {
        if (!last) return {ok: false, error: 'No overview to continue from: lay out without start first.'};
        return run({...sent, start: {...start, nodes: placesOf(last)}});
      }
      if (!last) return {ok: false, error: 'No overview to continue from: lay out without start first.'};
      // A new graph with `start: {}` continues from the last places by id, as the engine's session does (#241).
      if (request.graph) return run({...sent, start: {...start, nodes: placesOf(last)}});
      if (clustersAsked(request) !== clusters) return {ok: false, error: 'The clusters changed since the last overview; lay out without start.'};
      if (byPlaces) {
        const answer = await run({...sent, start: {...start, nodes: placesOf(last)}});
        if (!answer.ok) return answer;
        const {continuation: _own, ...overview} = answer.overview;
        return {...answer, overview};
      }
      sent.start = {...start, x: last.x, y: last.y, r: last.r};
    } else if (start && start.x !== undefined && start.nodes === undefined && byPlaces && !request.graph && last &&
        clustersAsked(request) === clusters) {
      // Positions by index after a continuation by id belong to the clusters of that answer (the engine's session lays
      // out on the hierarchy it has); an engine given the graph again would cluster it anew and apply them to other
      // clusters. They are sent as places by id, or refused where they do not fit, as the resident session does (#241).
      const converted = placesAtIndex(last, start);
      if (converted.error) return {ok: false, error: converted.error};
      const {x: _x, y: _y, r: _r, ...rest} = start;
      const answer = await run({...sent, start: {...rest, nodes: converted.nodes}});
      if (!answer.ok) return answer;
      const {continuation: _own, ...overview} = answer.overview;
      return {...answer, overview};
    }
    return run(sent);
  };
  // A read of the overview's graph, after the changes before it: the session's graph, or the one kept here.
  const read = request => {
    const mine = generation;
    const result = queue.then(async () => {
      if (!started) return {ok: false, error: 'No graph yet: open one first.'};
      const answer = resident ? await (await opened).run(request) : await run({...request, graph});
      return mine === generation ? answer : {ok: false, stale: true, error: 'A new graph overtook this read.'};
    });
    queue = result.catch(() => {});
    return result;
  };
  const enqueue = (request, fresh) => {
    if (fresh) generation++;
    const mine = generation;
    const result = queue.then(async () => {
      if (mine !== generation) return {ok: false, stale: true, error: 'A new graph overtook this overview.'};
      const answer = await send(request);
      if (mine !== generation) return {ok: false, stale: true, error: 'A new graph overtook this overview.'};
      if (answer.ok) {
        last = answer.overview;
        const sameClusters = clustersAsked(request) === clusters;
        clusters = clustersAsked(request);
        if (request.lenses) lenses = request.lenses;
        // An explicit start by index after a continuation by id stays on those clusters (converted in `send`) while the
        // graph stays; a new graph with `start: {}` continues by id.
        const start = request.start ?? (request.focus ? {carry: true} : undefined);
        byPlaces = !!start && (start.nodes !== undefined || (start.x === undefined ? (byPlaces || !!start.carry || !!request.graph) : byPlaces && !request.graph && sameClusters));
        if (fresh && !resident) graph = request.graph;
      }
      return answer;
    });
    queue = result.catch(() => {});
    return result;
  };

  return {
    /** Lays out `graph` with `request` (`options`, `intent`, `configSet`, `radii`, `threads`). */
    open(newGraph, request = {}) {
      pictures++;
      started = true;
      return enqueue({...request, op: 'overview', graph: newGraph}, true);
    },
    /** Provisional (#490): `open` in pictures (`overviewProgressively`): the first one within a node budget, then refinements. */
    openProgressively(newGraph, request = {}, init = {}) {
      const mine = ++pictures;
      let first = true;
      const lay = asked => {
        if (!first) return enqueue({...asked, op: 'overview'}, false);
        first = false;
        started = true;
        return enqueue({...asked, op: 'overview', graph: newGraph}, true);
      };
      return overviewProgressively(lay, request, {versioned: resident, ...init, isCurrent: () => mine === pictures && (init.isCurrent?.() ?? true)});
    },
    /** Provisional (#490): `layOut` in pictures (`overviewProgressively`). A later `open`, `layOut` or progressive request ends it. */
    layOutProgressively(request = {}, init = {}) {
      if (!started) return Promise.resolve({ok: false, error: 'No graph yet: open one first.'});
      const mine = ++pictures;
      const lay = asked => enqueue({...asked, op: 'overview'}, false);
      return overviewProgressively(lay, request, {versioned: resident, ...init, isCurrent: () => mine === pictures && (init.isCurrent?.() ?? true)});
    },
    /** Lays out the graph again; `start` without positions continues from the last overview. */
    layOut(request = {}) {
      if (!started) return Promise.resolve({ok: false, error: 'No graph yet: open one first.'});
      pictures++;
      const {graph: _ignored, ...rest} = request;
      return enqueue({...rest, op: 'overview'}, false);
    },
    /**
     * Provisional: the paths between two nodes of the overview's graph (`overviewTrace`: `{ok, found, reversed, length,
     * nodes, edges}`), read only; `mode` and `edgeKinds` as for `trace`. The viewer's `pathOf` maps them to its discs.
     */
    trace(from, to, {mode, edgeKinds} = {}) {
      return read({op: 'overviewTrace', from, to, ...(mode ? {mode} : {}), ...(edgeKinds ? {edgeKinds} : {})});
    },
    /** Provisional: the nodes within `hops` of a node of the overview's graph (`overviewNeighbourhood`), read only. */
    neighbourhood(nodeId, {hops, direction, edgeKinds} = {}) {
      return read({op: 'overviewNeighbourhood', ...(Array.isArray(nodeId) ? {nodeIds: nodeId} : {nodeId}),
        ...(hops !== undefined ? {hops} : {}), ...(direction ? {direction} : {}), ...(edgeKinds ? {edgeKinds} : {})});
    },
    /** The last overview (`{ids, parent, x, y, r, …}`), or null. */
    get overview() { return last; },
    /** Whether the graph stays in the engine. */
    get resident() { return resident; },
    /** Ends the session (frees the graph in the engine). */
    async close() {
      generation++;
      graph = last = null;
      started = false;
      if (resident) await (await opened).close();
    },
  };
}
