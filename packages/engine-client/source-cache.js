// A cache of resident sessions, one per source, next to the host's database (provisional; #276, ADR 0023 addendum
// "An in-memory graph for views"). Pure: no I/O of its own; the host's `GraphSource` reads the database, the engine is
// the WASM engine or `@arqlet/node` (anything `createSession` takes with `openSession`).
//
// - one session per source, loaded on first use, kept under a byte budget (least recently used idle source goes first);
// - a new revision of the source is applied by `session.diff` (#277), or, where the session has no `diff` or the diff
//   cannot carry the change, by importing it again (the view state of that source starts over: reported as `import`);
// - every call for one source runs after the one before (the session is one writer); different sources run in parallel;
// - a failed refresh drops the source's session, so the next use loads it again (recovery is a reload, never a guess);
// - optional warm start (#305): where the source can hand over a stored snapshot (`loadSnapshot`), a source is started
//   from it and brought to the latest revision by `diff` instead of being imported (see `warmStart` below).
import {createSession as defaultCreateSession, MAX_VIEW_LIMIT} from './session.js';
import {createViewController} from './view-controller.js';
import {createSnapshotRecord} from './snapshot-record.js';

const fail = (code, message, extra = {}) => Object.assign(new Error(message), {code, ...extra});

// `{nodes: {id: {key: value}}, edges}` as the `set` of a payload change; null when it holds nothing.
const setOf = payload => {
  const set = {};
  if (payload?.nodes && Object.keys(payload.nodes).length) set.nodes = payload.nodes;
  if (payload?.edges && Object.keys(payload.edges).length) set.edges = payload.edges;
  return Object.keys(set).length ? {set} : null;
};


// An engine without a session operation answers in one of these ways: its own "unsupported operation" / "unknown op", or, for an
// operation older than its session protocol, a serde error on the request it tried to read as a snapshot ("invalid type: null,
// expected struct Snapshot", "unknown variant `layoutMode`"). All mean "the engine lacks it", so the cache falls back.
const lacksOp = error => /unsupported operation|unknown op|unknown variant|invalid type: null, expected struct Snapshot/i.test(String(error));

/**
 * Creates the cache. `source` is the host's `GraphSource`. The engine is `engine` (shared by all sessions: `@arqlet/node`,
 * or one WASM engine) or `openEngine(sourceId)` (one per source, for example a worker; `closeEngine(engine)` ends it when
 * its source is evicted). `budgetBytes` bounds the estimated heap of all resident sources together (default: no bound).
 * `importLimit` and `importOptions` are those of `session.import`. A hierarchical source with more nodes than the limit (default
 * `MAX_VIEW_LIMIT`) is imported with `{levelOfDetail: {nodes: limit}}` unless `importOptions` is given (it wins as a whole;
 * `{}` opts out): the whole structure is kept, containers collapsed, and diffs stay possible (ADR 0031). `allowRollback` (default false): a source whose latest
 * revision is a lower number than the one held is applied too (a restored database); otherwise it is not applied (see
 * `how: 'behind'`). `layoutMode` (provisional, #294): `'onDemand'` (the default) puts each session in the engine's on-demand
 * layout mode: a refresh by `diff` updates the source graph at once and leaves the layout pending until something asks for
 * the view, so an idle source costs no layout (several revisions are laid out once). An engine without the mode is detected
 * and keeps laying out per patch; `'immediate'` opts out (a layout per patch, as before). `recovery` (provisional, #250, default true; `false` opts out, an object sets the session's
 * `checkpoint`, `overhead`, `maxJournal` and `maxJournalBytes`): a source whose engine session was evicted (the host's byte
 * limit, a restart) is reopened from the session's checkpoint and journal instead of being imported again, when the source's
 * revision is the one the session holds; otherwise it is loaded again as before.
 * `maxRounds` (provisional, #278, default 8): how many demands of one `query`, `details` or `find` the cache satisfies before it
 * gives up (error code `demand`). `createSession` replaces the engine-client's (tests). Provisional (#305): with `source.loadSnapshot` a source is
 * started from its stored snapshot (`how: 'snapshot'`), and with `source.saveSnapshot` and `saveSnapshotAfterImport`
 * (default false) the cache stores one after each import that started a source; `verifyDigest` (default true) checks a
 * stored snapshot's source graph against the digest its record carries (a hash of the graph per cold start: 0.33 s at 1M
 * nodes on the measured machine); the records the cache saves always carry the digest.
 */
export function createSourceCache({source, engine, openEngine, closeEngine, budgetBytes = Infinity, importLimit, importOptions, allowRollback = false, layoutMode = 'onDemand', index, maxRounds = 8, recovery = true, createSession = defaultCreateSession, saveSnapshotAfterImport = false, snapshotFormat = 'json', verifyDigest = true} = {}) {
  if (!source || typeof source.loadRevision !== 'function' || typeof source.latestRevision !== 'function') {
    throw TypeError('createSourceCache needs a source with latestRevision and loadRevision');
  }
  if (!engine && !openEngine) throw TypeError('createSourceCache needs an engine or openEngine');
  if (layoutMode !== 'onDemand' && layoutMode !== 'immediate') throw TypeError("layoutMode is 'onDemand' or 'immediate'");
  const recoveryOptions = recovery === false ? null : (recovery === true ? {} : recovery);
  const entries = new Map();   // sourceId -> {session, engine, revision, used, keys, touched, dropAfter, options, track}
  const held = new Map();      // sourceId -> bytes counted against the budget (an estimate while it loads, then measured)
  const pending = new Map();   // sourceId -> calls queued or running: a source with any is never evicted
  const running = new Set();   // sourceIds whose callback is running
  const locks = new Map();
  const noDiff = new WeakSet(); // engines that answered "Unsupported operation" to diff (an older engine)
  const noLayoutMode = new WeakSet(); // engines without the on-demand layout mode (#294)
  // Calls made inside a callback know which sources their caller holds (Node: AsyncLocalStorage; elsewhere not detected).
  const als = globalThis.process?.getBuiltinModule?.('node:async_hooks')?.AsyncLocalStorage;
  const inside = als ? new als() : null;
  let tick = 0;
  let closed = false;
  const stats = {loads: 0, refreshes: {diff: 0, import: 0, unchanged: 0, behind: 0}, evictions: 0, failures: 0, estimateFailures: 0, recoveries: 0, recoveryFailures: 0,
    snapshots: {started: 0, diffed: 0, saved: 0, saveFailures: 0, rejected: {}}};
  const engineVersions = new WeakMap(); // engine -> Promise of the engine version a snapshot must carry (#305)

  const exclusive = (id, fn) => {
    const run = (locks.get(id) ?? Promise.resolve()).then(fn);
    const tail = run.catch(() => {});
    locks.set(id, tail);
    tail.then(() => { if (locks.get(id) === tail) locks.delete(id); });
    return run;
  };
  const heldTotal = () => { let n = 0; for (const b of held.values()) n += b; return n; };
  const quiet = promise => Promise.resolve(promise).catch(() => {});

  const drop = async id => {
    const entry = entries.get(id);
    entries.delete(id);
    held.delete(id);
    if (!entry) return false;
    try { await entry.session.close(); } finally { if (openEngine) await closeEngine?.(entry.engine); }
    return true;
  };

  // Evicts idle sources (none queued or running), least recently used first, until `fits()`; false when none is left.
  const evictUntil = async (id, fits) => {
    while (!fits()) {
      const idle = [...entries].filter(([other]) => other !== id && !pending.get(other)).sort((a, b) => a[1].used - b[1].used)[0];
      if (!idle) return false;
      // Under the other source's lock; a call that arrived meanwhile keeps it.
      if (await exclusive(idle[0], () => pending.get(idle[0]) ? false : drop(idle[0]))) stats.evictions++;
    }
    return true;
  };

  const admit = async (id, need) => {
    if (need > budgetBytes) throw fail('tooLarge', `Source ${id} needs about ${need} bytes, the budget is ${budgetBytes}`, {need});
    const fits = () => heldTotal() - (held.get(id) ?? 0) + need <= budgetBytes;
    if (!await evictUntil(id, fits)) throw fail('budget', `No idle source to evict for ${id} (${need} bytes, budget ${budgetBytes})`, {need});
    held.set(id, need);
  };

  const measure = async (id, session) => {
    try {
      const memory = await session.memory();
      if (memory.ok) held.set(id, memory.total);
    } catch { /* the estimate stays */ }
  };

  const numeric = (revision, minRevision, id) => {
    if (minRevision === undefined) return;
    if (typeof minRevision !== 'number' || (revision !== undefined && typeof revision !== 'number')) {
      throw fail('type', `minRevision needs number revisions (source ${id}: ${typeof revision}, asked ${typeof minRevision}); text revisions compare by equality only`);
    }
  };
  const refuseBelow = (revision, minRevision, id) => {
    if (minRevision !== undefined && !(revision >= minRevision)) {
      throw fail('stale', `The source ${id} has revision ${revision}, ${minRevision} was asked for`, {revision, minRevision});
    }
  };
  // A numerically lower revision than the one held, and rollback not asked for.
  const lags = (revision, held) => !allowRollback && typeof revision === 'number' && typeof held === 'number' && revision < held;

  // The options of an import of `graph`: the caller's `importOptions` if given (even `{}`: the opt-out), else, for a
  // hierarchical source over the import limit, a level of detail within the limit (the whole structure is kept, containers
  // collapsed, instead of the engine's `limit` dropping nodes); anything else gets none, as before. A flat graph has no
  // container to collapse, so the limit still selects.
  const hierarchical = nodes => nodes.some(n => n.parentId !== undefined && n.parentId !== null);
  const optionsFor = graph => {
    if (importOptions) return importOptions;
    const nodes = graph.nodes ?? [];
    const limit = importLimit ?? MAX_VIEW_LIMIT;
    return nodes.length > limit && hierarchical(nodes) ? {levelOfDetail: {nodes: limit}} : undefined;
  };

  const importInto = async (session, graph, payload) => {
    const options = optionsFor(graph);
    const imported = await session.import(graph, {...(importLimit !== undefined ? {limit: importLimit} : {}), ...(options ? {options} : {})});
    if (!imported.ok) throw fail('engine', `import failed: ${imported.error ?? 'unknown'}`);
    const set = setOf(payload);
    if (set) {
      const answer = await session.payload(set);
      if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
    }
    // Provisional (#278): a source that can load properties and brought none (`payload` left out) is read on demand: the
    // session knows that nothing is loaded, and a query that needs a property asks for it instead of reading null.
    if (payload === undefined && typeof source.loadProperties === 'function') {
      const answer = await session.payload({loaded: {}});
      if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
    }
  };
  // Whether a source is refreshed by diff is the engine's to say (#293): a session whose import dropped nodes (its snapshot
  // has `sourceBounded`: a flat graph over the limit; a hierarchical one collapses containers and keeps the whole graph)
  // answers a diff as not expressible, and the cache imports. No node count decides it here.

  // The session of a source, with recovery (#250) where it is on. `track.revision` is the revision the session's source graph is
  // (kept up to date by every import and diff); the graph the engine asks for is that revision's: the source's latest, when it
  // still is that revision (the engine checks it against its digest), else the error `stale` and the source is loaded again.
  const newSession = (eng, id, track) => createSession(eng, {resident: true, ...(index ? {index} : {}), ...(recoveryOptions ? {recovery: {...recoveryOptions, keepSource: false,
    source: async () => {
      const latest = await source.loadRevision(id);
      if (latest.revision !== track.revision) throw fail('stale', `The source ${id} moved from revision ${track.revision} to ${latest.revision}`);
      return latest.graph;
    }}} : {})});

  // Provisional (#354): tells the engine the host's key for the source graph it holds (the engine answers a `diff` by key from it);
  // an engine without the operation is left alone.
  const recordKey = async (session, key) => {
    if (key === undefined || typeof session.revisionKey !== 'function') return;
    try { await session.revisionKey(key); } catch { /* the cache compares keys itself; the engine's copy is an extra */ }
  };

  const load = async (id, minRevision) => {
    if (typeof source.loadSnapshot === 'function') {
      const warm = await warmStart(id, minRevision);
      if (warm) return warm;
    }
    const rev = await source.loadRevision(id);
    numeric(rev.revision, minRevision, id);
    refuseBelow(rev.revision, minRevision, id);
    let eng;
    let session;
    // The revision the session's import graph came from: what recovery can ask the source for (#250).
    const track = {revision: rev.revision};
    try {
      eng = openEngine ? await openEngine(id) : engine;
      session = newSession(eng, id, track);
      // Feature detection (#294): a session or an engine without the mode keeps laying out per patch.
      if (layoutMode === 'onDemand' && typeof session.layoutMode === 'function' && !noLayoutMode.has(eng)) {
        const mode = await session.layoutMode('onDemand');
        if (!mode?.ok) {
          // Only an engine that does not know the operation is left alone; any other refusal is an error of the load.
          if (!lacksOp(mode?.error)) throw fail('engine', `layoutMode failed: ${mode?.error ?? 'unknown'}`);
          noLayoutMode.add(eng);
        }
      }
      // Admission by the estimated peak of the import, before it runs; after it the measured size counts. Where the
      // estimate fails, a conservative size (2 KiB per node, 512 B per edge: above the measured peaks) is used and counted.
      const estimate = await session.estimate({op: 'import', graph: rev.graph, ...(importLimit !== undefined ? {limit: importLimit} : {})});
      let need;
      if (estimate.ok) need = estimate.estimate.bytes;
      else {
        // The view's share of the graph: at most the import limit's nodes, the edges in proportion.
        stats.estimateFailures++;
        const n = rev.graph.nodes.length;
        const shown = Math.min(n, importLimit ?? MAX_VIEW_LIMIT);
        need = shown * 2048 + Math.round((rev.graph.edges?.length ?? 0) * (n ? shown / n : 0)) * 512;
      }
      await admit(id, need);
      await importInto(session, rev.graph, rev.payload);
      await recordKey(session, rev.key);
      const entry = {sourceId: id, session, engine: eng, revision: rev.revision, key: rev.key, used: ++tick, keys: new Map(), touched: false, dropAfter: false, track, options: optionsFor(rev.graph)};
      entries.set(id, entry);
      await measure(id, session);
      stats.loads++;
      if (saveSnapshotAfterImport) await saveBack(entry);
      return entry;
    } catch (error) {
      stats.failures++;
      held.delete(id);
      entries.delete(id);
      if (session) await quiet(session.close());
      if (openEngine && eng) await quiet(closeEngine?.(eng));
      throw error;
    }
  };

  // ---- Warm start from a stored snapshot (provisional, #305) ----

  const stable = value => JSON.stringify(value, (key, x) => (x && typeof x === 'object' && !Array.isArray(x)
    ? Object.fromEntries(Object.entries(x).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) : x));
  // The engine version a snapshot must carry: what the engine writes into a snapshot (a tiny import, exported; once per engine).
  const engineVersionOf = eng => {
    if (!engineVersions.has(eng)) {
      engineVersions.set(eng, (async () => {
        const probe = createSession(eng, {resident: true});
        try {
          const imported = await probe.import({nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []}, {limit: 1});
          return imported.ok ? (await probe.exportSnapshot())?.engineVersion ?? null : null;
        } catch { return null; } finally { await quiet(probe.close()); }
      })());
    }
    const known = engineVersions.get(eng);
    // A probe that failed is not remembered: the next start asks again.
    known.then(version => { if (version === null && engineVersions.get(eng) === known) engineVersions.delete(eng); });
    return known;
  };
  const reject = reason => {
    stats.snapshots.rejected[reason] = (stats.snapshots.rejected[reason] ?? 0) + 1;
    return null;
  };

  // Starts the source from `source.loadSnapshot(id)` -> `{revision, snapshot, content?, sequence?, options?, limit?, bytes?, digest?}`:
  // the snapshot is loaded (no import, no layout) and, where the source's latest revision is another one, brought there by
  // `diff` (`refresh`). Resolves the new entry, or null (and counts the reason in `stats().snapshots.rejected`) where the
  // stored snapshot cannot be used and the source is to be imported: `absent`, `error` (loadSnapshot threw), `invalid`,
  // `lean` (no source graph in it: nothing to diff against), `options` (made with another `importLimit` or `importOptions`),
  // `ahead` (a lower revision than the stored one, and no `allowRollback`), `bounded` (the snapshot is of a selection, `sourceBounded`: a diff cannot
  // continue it), `engineVersion` (made by another engine version or schema), `digest` (the source graph
  // is not the one the record's digest names), `refresh` (the diff to the latest revision failed). A stale `minRevision`
  // and a budget that cannot hold the source are errors, as for an import.
  const warmStart = async (id, minRevision) => {
    let record;
    try { record = await source.loadSnapshot(id); } catch { return reject('error'); }
    if (record === null || record === undefined) return reject('absent');
    // Provisional (#827): a record of the binary file (`binary`, a Uint8Array) in place of the JSON snapshot: what is in it (the
    // graph, the engine version) is for the engine to check when it loads it, so the checks that read the snapshot are the engine's.
    const file = record.binary;
    // Provisional (#1133): the file may be an iterable of `Uint8Array` chunks (a stream the host reads from its store): the engine reads
    // it as it comes. A stream that is cut or wrong is refused as `invalid`, as a damaged buffer is.
    const streamed = file !== undefined && !(file instanceof Uint8Array) && (typeof file[Symbol.asyncIterator] === 'function' || typeof file[Symbol.iterator] === 'function');
    if (file !== undefined && !streamed && !(file instanceof Uint8Array)) return reject('invalid');
    const snap = file ? undefined : record.snapshot;
    if (!file && (!snap || typeof snap !== 'object')) return reject('invalid');
    if (record.revision === undefined) return reject('invalid');
    if (!file && !snap.sourceGraph) return reject(snap.sourceDigest ? 'lean' : 'invalid');
    // Provisional (#349): the snapshot of a bounded import holds the whole graph beside its selection (`fullGraph`).
    const whole = file ? undefined : snap.fullGraph ?? snap.sourceGraph;
    // Without a graph to derive them from, the options a file was made with are the ones this cache derives: its own `importOptions`,
    // or none, or the level of detail that the import limit makes (what `optionsFor` gives a graph above the limit).
    const options = file ? undefined : optionsFor(whole);
    const derived = importOptions ? [importOptions] : [undefined, {levelOfDetail: {nodes: importLimit ?? MAX_VIEW_LIMIT}}];
    if ((file ? !derived.some(o => stable(record.options) === stable(o)) : stable(record.options) !== stable(options)) || record.limit !== importLimit) return reject('options');
    const latest = await source.latestRevision(id);
    const current = latest === record.revision;
    if (!current && lags(latest, record.revision)) return reject('ahead');
    numeric(latest, minRevision, id);
    refuseBelow(latest, minRevision, id);
    const nodes = whole?.nodes?.length ?? importLimit ?? MAX_VIEW_LIMIT;
    // A snapshot of a selection of an earlier engine (`sourceBounded` without `fullGraph`: its source graph is only what the
    // import kept) cannot be compared with a newer revision: the engine would refuse the diff, so it is imported rather than
    // loaded first. A bounded snapshot with its whole graph (#349) and a hierarchical graph over the limit (no `sourceBounded`:
    // containers collapse, no node is dropped) are caught up by diff.
    if (!file && !current && snap.sourceBounded !== undefined && snap.sourceBounded !== null && !snap.fullGraph) return reject('bounded');
    let eng;
    let session;
    let undone = false;
    const track = {revision: record.revision};
    const undo = async () => {
      if (undone) return;
      undone = true;
      held.delete(id);
      entries.delete(id);
      if (session) await quiet(session.close());
      if (openEngine && eng) await quiet(closeEngine?.(eng));
    };
    try {
      eng = openEngine ? await openEngine(id) : engine;
      if (!file && (snap.schemaVersion !== 1 || (await engineVersionOf(eng)) !== snap.engineVersion)) { await undo(); return reject('engineVersion'); }
      session = newSession(eng, id, track);
      if (layoutMode === 'onDemand' && typeof session.layoutMode === 'function' && !noLayoutMode.has(eng)) {
        const mode = await session.layoutMode('onDemand');
        if (!mode?.ok) {
          if (!lacksOp(mode?.error)) throw fail('engine', `layoutMode failed: ${mode?.error ?? 'unknown'}`);
          noLayoutMode.add(eng);
        }
      }
      // Admission by the size the record names (the measured memory of the session that was stored); without it, as for an
      // import whose estimate failed: the view's share of the graph at a conservative size (see `load`).
      const shown = Math.min(nodes, importLimit ?? MAX_VIEW_LIMIT);
      const need = Number.isFinite(record.bytes) ? record.bytes
        : file ? shown * 3072
          : shown * 2048 + Math.round((whole.edges?.length ?? 0) * (nodes ? shown / nodes : 0)) * 512;
      await admit(id, need);
      let content = record.content && typeof record.content === 'object' ? record.content : undefined;
      let restored;
      if (file) {
        if (typeof session.restoreBinary !== 'function') { await undo(); return reject('invalid'); }
        restored = await session.restoreBinary(file);
        // The engine refuses a file of another engine version or format, and one that is damaged.
        if (!restored?.ok && /engineMismatch|unsupportedFormat/.test(String(restored?.error))) { await undo(); return reject('engineVersion'); }
        const held = restored?.ok ? await session.content() : undefined;
        content = held?.ok ? held : undefined;
      } else restored = await session.restore(snap, {content, sequence: record.sequence});
      if (!restored?.ok) { await undo(); return reject('invalid'); }
      // What the engine says the snapshot was made by, against what a fresh import would use now (a record can say what it likes):
      // the view limit where the snapshot knows it, and the level of detail's node bound.
      const stored = restored.stored;
      if (stored) {
        const wanted = importOptions ? importOptions.levelOfDetail?.nodes : (restored.stored.nodes ?? 0) > (importLimit ?? MAX_VIEW_LIMIT) ? (importLimit ?? MAX_VIEW_LIMIT) : undefined;
        const has = stored.options?.levelOfDetail?.nodes;
        if ((stored.limit !== null && stored.limit !== (importLimit ?? MAX_VIEW_LIMIT)) || (wanted !== undefined && has !== undefined && has !== wanted)) { await undo(); return reject('options'); }
      }
      if (verifyDigest && record.digest !== undefined) {
        // A session whose layout is pending answers the digest with the load: the digest operation would make the layout.
        const answer = restored.digest !== undefined ? {ok: true, digest: restored.digest}
          : typeof session.apply === 'function' ? await session.apply({op: 'digest'}) : null;
        if (!answer?.ok || answer.digest !== record.digest) { await undo(); return reject('digest'); }
      }
      // A record without content (made by hand) of a source that loads properties on demand starts in that mode, as an import does.
      const hasContent = Boolean(content && (Object.keys(content.nodes ?? {}).length || Object.keys(content.edges ?? {}).length));
      if (!content?.loaded && !hasContent && typeof source.loadProperties === 'function') {
        const answer = await session.payload({loaded: {}});
        if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
      }
      const entry = {sourceId: id, session, engine: eng, revision: record.revision, used: ++tick, keys: new Map(), touched: hasContent, dropAfter: false, warm: true, track, options};
      entries.set(id, entry);
      await measure(id, session);
      if (!current) {
        try {
          if (await refresh(id, entry, minRevision) === 'diff') stats.snapshots.diffed++;
        } catch (error) {
          // The host's own limits are errors; anything else the diff could not do is an import instead. (A refresh that
          // failed half way has dropped the session itself.)
          if (entries.get(id) === entry) await undo(); else undone = true;
          if (error.code === 'stale' || error.code === 'type') throw error;
          return reject('refresh');
        }
      }
      stats.snapshots.started++;
      stats.loads++;
      return entry;
    } catch (error) {
      if (!undone) stats.failures++;
      await undo();
      throw error;
    }
  };

  // Hands the resident source's snapshot to `source.saveSnapshot` (after an import, or when asked); a host that fails to
  // store it does not fail the call that caused it (counted in `stats().snapshots.saveFailures`).
  const saveBack = async (entry, format = snapshotFormat) => {
    if (typeof source.saveSnapshot !== 'function') return false;
    try {
      const record = await createSnapshotRecord(entry.session, {revision: entry.revision, options: entry.options, limit: importLimit,
        ...(format === 'json' ? {} : {binary: true, pending: format === 'pending'})});
      await source.saveSnapshot(entry.sourceId, record);
      stats.snapshots.saved++;
      return true;
    } catch {
      stats.snapshots.saveFailures++;
      return false;
    }
  };

  // Brings a resident source to the host's latest revision. Returns how: `diff`, `import`, `unchanged` or `behind`.
  const refresh = async (id, entry, minRevision) => {
    // Provisional (#354): a source that can say the key of its latest revision without reading it is not read when the key is
    // the one held: the content did not change (its revision number did).
    if (entry.key !== undefined && typeof source.latestKey === 'function') {
      // One read gives the key and its revision together. A bare key (compatibility) is bracketed by two reads of the
      // revision: when a commit came between them the pair is not trusted and the revision is loaded.
      const before = await source.latestRevision(id);
      let latest = await source.latestKey(id);
      let number;
      if (latest !== null && typeof latest === 'object') {
        number = latest.revision;
        latest = latest.key;
      } else {
        const after = await source.latestRevision(id);
        number = before === after ? after : undefined;
      }
      // Local edits to a cache-owned session are not reset when only the revision number moved (the content is the same).
      if (number !== undefined && latest === entry.key && !lags(number, entry.revision) && (minRevision === undefined || number >= minRevision)) {
        entry.track.revision = number;
        entry.revision = number;
        stats.refreshes.unchanged++;
        return 'unchanged';
      }
    }
    const rev = await source.loadRevision(id);
    if (rev.revision === entry.revision) { stats.refreshes.unchanged++; return 'unchanged'; }
    // The same key as the held revision's: the same content, so nothing is compared or sent (the properties are the revision's too).
    if (rev.key !== undefined && rev.key === entry.key && !lags(rev.revision, entry.revision)
        && (minRevision === undefined || !(rev.revision < minRevision))) {
      entry.track.revision = rev.revision;
      entry.revision = rev.revision;
      stats.refreshes.unchanged++;
      return 'unchanged';
    }
    numeric(rev.revision, minRevision, id);
    // Checked before anything changes: a call that will be refused never moves the session.
    if (lags(rev.revision, entry.revision)) { stats.refreshes.behind++; return 'behind'; }
    refuseBelow(rev.revision, minRevision, id);
    let how = 'import';
    try {
      // Feature detection: a session or an engine without `diff` takes the revision as a new import.
      if (typeof entry.session.diff === 'function' && !noDiff.has(entry.engine)) {
        const answer = await entry.session.diff(rev.graph, {payload: rev.payload, apply: true, ...(rev.key !== undefined ? {revisionKey: rev.key} : {})});
        if (!answer.ok) {
          if (lacksOp(answer.error)) noDiff.add(entry.engine);
          // A refused diff changed nothing (all or nothing): the session stays as it was.
          else throw fail('engine', `diff refused: ${answer.error ?? 'unknown'}`, {refused: true});
        } else if (answer.empty || answer.applied || answer.changed) how = 'diff';
      }
      if (how === 'diff') entry.track.revision = rev.revision;
      if (how === 'import') {
        entry.track.revision = rev.revision;
        await importInto(entry.session, rev.graph, rev.payload);
        await recordKey(entry.session, rev.key);
      } else if (rev.payload === undefined && entry.touched) {
        // What was loaded described the old revision: released (the session stays in on-demand mode, nothing loaded).
        const released = await entry.session.release(['content']);
        if (!released.ok) throw fail('engine', `release failed: ${released.error ?? 'unknown'}`);
      }
      // Properties belong to a revision: after a payload (complete) or an import, what was loaded is gone.
      entry.keys.clear();
      entry.touched = false;
    } catch (error) {
      if (error.refused) throw error;
      // The session may be half way: drop it, the next use loads the source again.
      stats.failures++;
      await quiet(drop(id));
      throw error;
    }
    entry.revision = rev.revision;
    entry.key = rev.key;
    stats.refreshes[how]++;
    await measure(id, entry.session);
    return how;
  };

  // The resident entry for `id`, loaded or refreshed as needed.
  const ensure = async (id, {minRevision, refresh: mode = 'ifStale'} = {}) => {
    let entry = entries.get(id);
    let recovered = false;
    // A resident source whose engine session is gone is recovered by the session (#250) before anything else is asked of it;
    // one that cannot be recovered is dropped and loaded again.
    if (entry && recoveryOptions && typeof entry.session.ping === 'function') {
      const alive = await entry.session.ping();
      if (!alive.ok) {
        stats.recoveryFailures++;
        await quiet(drop(id));
        entry = undefined;
      } else if (alive.recovered) {
        stats.recoveries++;
        recovered = true;
      }
    }
    let how = entry ? null : 'load';
    if (!entry) {
      entry = await load(id, minRevision);
      if (entry.warm) { how = 'snapshot'; delete entry.warm; }
    } else {
      numeric(entry.revision, minRevision, id);
      if (mode !== 'never') {
        const latest = await source.latestRevision(id);
        if (latest === entry.revision) how = 'unchanged';
        else if (lags(latest, entry.revision)) { stats.refreshes.behind++; how = 'behind'; }
        else {
          numeric(latest, minRevision, id);
          refuseBelow(latest, minRevision, id);
          how = await refresh(id, entry, minRevision);
        }
      }
    }
    // A source that is behind is served as held, unless the caller needs more than the held revision.
    refuseBelow(entry.revision, minRevision, id);
    entry.used = ++tick;
    if (recovered) {
      if (how === 'unchanged' || how === null) how = 'recovered';
      await measure(id, entry.session);
    }
    return {entry, how, recovered};
  };

  const enter = id => pending.set(id, (pending.get(id) ?? 0) + 1);
  const leave = id => { const n = pending.get(id) - 1; if (n) pending.set(id, n); else pending.delete(id); };

  // Runs `work(entry, info)` for `id` under its lock, counted as pending from the moment it is called.
  const call = (id, options, work) => {
    if (closed) return Promise.reject(fail('closed', 'The source cache is closed'));
    const held_ = inside?.getStore();
    if (held_?.has(id)) return Promise.reject(fail('nested', `use(${id}) was called from inside a callback for ${id}; it would wait for itself`));
    enter(id);
    const run = exclusive(id, async () => {
      running.add(id);
      try {
        const {entry, how, recovered} = await ensure(id, options);
        if (how && how !== 'unchanged') await evictUntil(id, () => heldTotal() <= budgetBytes);
        const info = {revision: entry.revision, how, ...(how === 'behind' ? {behind: true} : {}), ...(recovered ? {recovered: true} : {})};
        return await (inside ? inside.run(new Set([...(held_ ?? []), id]), () => work(entry, info)) : work(entry, info));
      } finally {
        running.delete(id);
        // The callback may have grown the session: count it, and make room if the total is over.
        const entry = entries.get(id);
        if (entry) {
          await measure(id, entry.session);
          if (entry.dropAfter) { entry.dropAfter = false; if (await quiet(drop(id))) stats.evictions++; }
        }
      }
    });
    // After the call, outside its lock (a lock held while taking another's could wait in a cycle): the call no longer
    // pins its source, and idle sources go if the total is over the budget.
    const after = async () => { leave(id); await quiet(evictUntil(id, () => heldTotal() <= budgetBytes)); };
    return run.then(async value => { await after(); return value; }, async error => { await after(); throw error; });
  };

  // Loads `keys` (null: every key) of `ids` from the source into the session's content and marks `loaded`.
  const load_ = async (entry, revision, ids, keys, loaded) => {
    if (typeof source.loadProperties !== 'function') throw fail('unsupported', 'The source has no loadProperties');
    const got = await source.loadProperties(entry.sourceId, revision, ids, keys);
    const set = setOf(got);
    const answer = await entry.session.payload({...(set ?? {}), loaded});
    if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
    entry.touched = true;
  };

  // The ids of the elements of `kinds` (labels for nodes, types for edges; none: every element), from the engine's structure.
  const idsOf = async (entry, on, kinds) => {
    const quote = k => `\`${String(k).replaceAll('`', '``')}\``;
    const ids = [];
    for (const kind of kinds?.length ? kinds : [null]) {
      const text = on === 'nodes'
        ? `MATCH (n${kind === null ? '' : `:${quote(kind)}`}) RETURN n.id`
        : `MATCH ()-[r${kind === null ? '' : `:${quote(kind)}`}]->() RETURN r.id`;
      const answer = await entry.session.query(text, {maxRows: Number.MAX_SAFE_INTEGER, maxSteps: Number.MAX_SAFE_INTEGER});
      if (!answer.ok) throw fail('engine', `listing ${on} failed: ${answer.error ?? 'unknown'}`);
      for (const row of answer.rows) ids.push(row[0]);
    }
    return ids;
  };

  // Satisfies one demand of the engine: loads what it names and tells the session what is loaded.
  const satisfy = async (entry, revision, demand) => {
    for (const column of demand.columns) {
      const {on, key} = column;
      if (column.ids) {
        await load_(entry, revision, {nodes: on === 'nodes' ? column.ids : [], edges: on === 'edges' ? column.ids : []}, [key], {columns: [column]});
      } else if (typeof source.loadColumn === 'function') {
        const got = await source.loadColumn(entry.sourceId, revision, {on, key, ...(column.kinds ? {kinds: column.kinds} : {})});
        const set = setOf({[on]: got});
        const answer = await entry.session.payload({...(set ?? {}), loaded: {columns: [column]}});
        if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
        entry.touched = true;
      } else {
        const ids = await idsOf(entry, on, column.kinds);
        await load_(entry, revision, {nodes: on === 'nodes' ? ids : [], edges: on === 'edges' ? ids : []}, [key], {columns: [column]});
      }
    }
    const {nodes, edges} = demand.rows;
    if (nodes.length || edges.length) await load_(entry, revision, {nodes, edges}, null, {rows: {nodes, edges}});
  };

  // Runs `ask(session, round)` and satisfies the demands it answers, under the source's lock.
  const demanding = (sourceId, options, ask) => call(sourceId, options, async (entry, {revision}) => {
    let round = 0;
    for (let satisfied = 0; ; satisfied++) {
      const answer = await ask(entry.session, round);
      if (answer?.ok || !answer?.demand) return answer;
      if (satisfied >= maxRounds) throw fail('demand', `The engine still asked for properties of ${sourceId} after ${maxRounds} rounds (last demand: ${answer.error})`, {demand: answer.demand});
      await satisfy(entry, revision, answer.demand);
      round = answer.demand.round;
    }
  });

  const api = {
    /**
     * Runs `fn(session, info)` on the source's session, after the calls before it for that source. The session is loaded on
     * first use and brought to the host's latest revision first (`refresh: 'never'` skips the check). `minRevision`
     * (numbers only) refuses with error code `stale` before anything is changed. `info`: `{revision, how}` with `how` one
     * of `load`, `diff`, `import`, `unchanged`, `behind` (the source's latest revision is a lower number than the held
     * one and was not applied; `allowRollback` applies it) or null. Errors have a `code`: `stale`, `type`, `tooLarge`,
     * `budget`, `engine`, `closed`, `nested`. Inside `fn`, `evict` of the same source drops it when `fn` ends and a
     * nested `use` of it is refused (`nested`; detected in Node).
     */
    use(sourceId, fn, options = {}) {
      return call(sourceId, options, (entry, info) => fn(entry.session, info));
    },

    /**
     * Provisional (#278): loads `keys` of `ids` (`{nodes?: [id], edges?: [id]}`) through
     * `source.loadProperties(sourceId, revision, ids, keys)` into the session's content, only what is not loaded yet, and
     * marks them loaded (an element without a value is known to have none). Properties belong to a revision: a refresh
     * drops them (they are asked for again). Resolves with the number of ids loaded. A host that asks the engine
     * (`query`, `details`, `find` below) does not need this; it is for loading ahead of a read.
     */
    properties(sourceId, ids, keys, options = {}) {
      return call(sourceId, options, async (entry, {revision}) => {
        if (typeof source.loadProperties !== 'function') throw fail('unsupported', 'The source has no loadProperties');
        const missing = {nodes: [], edges: []};
        for (const kind of ['nodes', 'edges']) {
          for (const id of ids[kind] ?? []) {
            if (keys.some(k => !entry.keys.get(`${kind}:${k}`)?.has(id))) missing[kind].push(id);
          }
        }
        const count = missing.nodes.length + missing.edges.length;
        if (!count) return 0;
        const columns = ['nodes', 'edges'].flatMap(on => (missing[on].length ? keys.map(key => ({on, key, ids: missing[on]})) : []));
        await load_(entry, revision, missing, keys, {columns});
        for (const kind of ['nodes', 'edges']) {
          for (const k of keys) {
            const have = entry.keys.get(`${kind}:${k}`) ?? new Set();
            for (const id of missing[kind]) have.add(id);
            entry.keys.set(`${kind}:${k}`, have);
          }
        }
        return count;
      });
    },

    /**
     * Provisional (#278): `session.query(text, init)` on the source's session, and when the engine answers a demand (a
     * property the query reads is not loaded), the cache loads it through `source.loadProperties` (a column demand by
     * its ids, or, for whole kinds, through `source.loadColumn` when the source has it, else by listing the ids with a
     * structure query; a row demand for all keys of the ids) and asks again, up to `maxRounds` demands. Resolves with
     * the engine's final answer: the rows, an error, or a demand refused for its size (`demandSize` over `maxDemand`).
     * Gives up with error code `demand` when the rounds run out. `init` is that of `session.query` plus `UseOptions`.
     */
    query(sourceId, text, init = {}) {
      const {minRevision, refresh, ...rest} = init;
      return demanding(sourceId, {minRevision, refresh}, (session, round) => session.query(text, {...rest, round}));
    },

    /**
     * Provisional (#336): satisfies a demand the engine answered (`{columns, rows, round}`) through `source.loadProperties`,
     * as `query` and `details` do, for a host that asks the session itself: `createViewController(session, {resolveDemand:
     * demand => cache.resolve(sourceId, demand)})`. A demand with no columns and only rows is a prefetch of those rows.
     */
    resolve(sourceId, demand, options = {}) {
      const {maxIds = 10_000, ...use} = options;
      const ids = demand.rows.nodes.length + demand.rows.edges.length + demand.columns.reduce((n, c) => n + (c.ids?.length ?? 0), 0);
      if (ids > maxIds) return Promise.reject(fail('demand', `The demand names ${ids} ids, more than maxIds (${maxIds})`, {demand}));
      return call(sourceId, use, (entry, {revision}) => satisfy(entry, revision, demand));
    },

    /** Provisional (#278): `session.details(target, init)` with the demand satisfied as for `query`. */
    details(sourceId, target, init = {}) {
      const {minRevision, refresh, ...rest} = init;
      return demanding(sourceId, {minRevision, refresh}, (session, round) => session.details(target, {...rest, round}));
    },

    /** Provisional (#278): `session.find(text, init)` with the demand satisfied as for `query` (`key` searches one property). */
    find(sourceId, text, init = {}) {
      const {minRevision, refresh, ...rest} = init;
      return demanding(sourceId, {minRevision, refresh}, (session, round) => session.find(text, {...rest, round}));
    },

    /**
     * Provisional (#278): the key catalog of the source at the revision held, `{nodes: {kind: [key]}, edges: {type: [key]}}`,
     * from the optional `source.listKeys`; null when the source has none. Nothing requires it: the engine asks for the
     * keys a query names, and for a computed key it asks for rows.
     */
    keys(sourceId, options = {}) {
      return call(sourceId, options, async (entry, {revision}) => (typeof source.listKeys === 'function' ? source.listKeys(sourceId, revision) : null));
    },

    /**
     * Ends the source's session now (its memory comes back); the next use loads it again. Resolves whether one was resident.
     * Called from inside a callback for the same source (or while one runs), the session is dropped when that call ends
     * and this resolves true at once.
     */
    evict(sourceId) {
      if (running.has(sourceId)) {
        const entry = entries.get(sourceId);
        if (entry) entry.dropAfter = true;
        return Promise.resolve(Boolean(entry));
      }
      return exclusive(sourceId, async () => {
        const gone = await drop(sourceId);
        if (gone) stats.evictions++;
        return gone;
      });
    },

    /**
     * Provisional (#381): a view controller driven from the source's cache entry. The entry is pinned (never evicted for the
     * budget) until `release()`. The controller's session is a facade: every call it makes on the entry's session runs under
     * the source's lock as a `use` does, with `refresh: 'never'` (a view does not move to a new revision by itself), so the
     * controller may run beside other calls for the source, and its `resolveDemand` is `resolve` (outside the lock, so it
     * is never nested). `handle.refresh()` brings the source to the host's latest revision and, if it changed, hands the
     * session's snapshot to the controller (`adopt`); a step the controller started on the old revision then answers stale.
     * Provisional (#403): `resync` is how the controller takes a new revision. `'log'` (the default): the session is the entry's
     * own, so the controller is not handed a snapshot (an export and a load of the whole of it) but draws again from the session,
     * when the session's change log covers the gap since the controller last took it (`changesSince` of the sequence it saw: an
     * import, a restore or a released log leave a gap); where it does not (also an engine without the log), the whole snapshot is
     * handed over as before. `'snapshot'`: always the whole snapshot. `refresh()` says which one it was (`resync`).
     * `controllerOptions` are those of `createViewController`. The entry's session is shared with every other user of the
     * source: the controller's steps change it (as `use` callbacks that edit do). Properties are loaded for the revision held
     * (`loadProperties` is asked for it; a source without history throws for an older one, and the cache does not retry).
     */
    async view(sourceId, options = {}) {
      const {controller: controllerOptions = {}, resync: resyncMode = 'log', ...use} = options;
      if (!['log', 'snapshot'].includes(resyncMode)) throw TypeError("resync is 'log' or 'snapshot'");
      if (closed) throw fail('closed', 'The source cache is closed');
      let released = false;
      enter(sourceId);
      const unpin = async () => { if (released) return; released = true; leave(sourceId); await quiet(evictUntil(sourceId, () => heldTotal() <= budgetBytes)); };
      try {
        // The entry this view is bound to. An explicit `evict`, a failed refresh or `dropAfter` can end it while pinned: the
        // handle then says `evicted` (never "not a function") until `refresh()` binds it to the reloaded entry.
        let bound = await call(sourceId, use, entry => entry);
        let seen = bound.revision;   // the source revision the controller last took
        // The number of the session's change log at that point (#403), or null where it is unknown (then the snapshot is handed over).
        const logHead = async () => {
          if (resyncMode !== 'log') return null;
          try {
            const answer = await call(sourceId, {refresh: 'never'}, e => e.session.content?.({nodeIds: []}));
            return answer?.ok && Number.isSafeInteger(answer.sequence) ? answer.sequence : null;
          } catch { return null; }
        };
        let sequence = await logHead();
        const gone = () => fail('evicted', `The session of ${sourceId} was dropped while the view held it; call refresh()`);
        const session = new Proxy({}, {
          get(_, name) {
            if (name === 'then') return undefined;
            const member = bound.session[name];
            if (typeof member !== 'function') return member;
            return (...args) => {
              if (released) return Promise.reject(fail('released', `The view of ${sourceId} was released`));
              if (entries.get(sourceId) !== bound) return Promise.reject(gone());
              return call(sourceId, {refresh: 'never'}, entry => {
                if (entry !== bound) throw gone();
                return entry.session[name](...args);
              });
            };
          },
        });
        const controller = createViewController(session, {
          ...controllerOptions,
          resolveDemand: controllerOptions.resolveDemand ?? (demand => api.resolve(sourceId, demand, {refresh: 'never'})),
        });
        return {
          controller,
          session,
          /**
           * Brings the source to the latest revision and compares the source revision the cache holds with the one the controller last took: the controller
           * adopts the session's snapshot when they differ, whoever moved it (this call or another `use`). After an eviction the
           * handle binds to the reloaded entry and the controller starts its history over.
           */
          async refresh(init = {}) {
            if (released) throw fail('released', `The view of ${sourceId} was released`);
            const {info, entry, revision} = await call(sourceId, {...use, ...init}, (entry, info) => ({info, entry, revision: entry.revision}));
            const rebound = entry !== bound;
            bound = entry;
            let cleared = false;
            let moved = rebound || revision !== seen || (info.how && !['unchanged', 'behind'].includes(info.how));
            // A `use` callback may have imported into the shared session without moving the source revision: the clear of the
            // log is then the only trace (the log says `resync`, or no longer knows the point).
            if (!moved && sequence !== null) {
              const log = await call(sourceId, {refresh: 'never'}, e => e.session.changesSince?.(sequence));
              cleared = log !== undefined && (!log?.ok || log.resync === true);
              moved = cleared;
            }
            if (moved) {
              const forget = rebound || cleared || ['import', 'load', 'recovered'].includes(info.how);
              let resync = 'snapshot';
              // The log covers the gap when the session went on from the point the controller saw by logged changes alone.
              if (!forget && sequence !== null) {
                const log = await call(sourceId, {refresh: 'never'}, e => e.session.changesSince?.(sequence));
                // A moved revision with no logged change is no gap the log covers (an engine that did not log it): the snapshot.
                // A cancelled resync did not take the state, so `seen` and `sequence` stay and the snapshot is handed over.
                if (log?.ok && !log.resync && Array.isArray(log.changes) && Number.isSafeInteger(log.sequence)
                  && (revision === seen || log.changes.length > 0)) {
                  const done = await controller.resync();
                  if (done.ok) { resync = 'log'; sequence = log.sequence; }
                }
              }
              if (resync === 'snapshot') {
                const snapshot = await call(sourceId, {refresh: 'never'}, e => e.session.exportSnapshot());
                if (snapshot) await controller.adopt(snapshot, {forget});
                // After the hand-over: `adopt` loads the snapshot into the session, which clears its log (a clear is a change).
                sequence = await logHead();
              }
              seen = revision;
              return {...info, resync};
            }
            return info;
          },
          release: async () => { if (released) return; try { controller.cancel(); } finally { await unpin(); } },
        };
      } catch (error) {
        await unpin();
        throw error;
      }
    },

    /**
     * Provisional (#305): stores the source's current snapshot through `source.saveSnapshot` (for a host that stores one
     * after a refresh as well, or on a schedule). The source is brought to the latest revision first. Resolves whether it
     * was stored (false: the source has no `saveSnapshot`, or storing failed: `stats().snapshots.saveFailures`).
     */
    saveSnapshot(sourceId, options = {}) {
      return call(sourceId, options, entry => saveBack(entry, options.format ?? snapshotFormat));
    },

    /** Read only: the budget, the bytes held, and per resident source its revision and bytes; counters of loads, refreshes, evictions, failures and estimates that failed (a conservative size was admitted). */
    stats() {
      return {
        budgetBytes, heldBytes: heldTotal(),
        sources: [...entries].map(([sourceId, e]) => ({sourceId, revision: e.revision, bytes: held.get(sourceId) ?? 0})),
        loads: stats.loads, refreshes: {...stats.refreshes}, evictions: stats.evictions, failures: stats.failures,
        estimateFailures: stats.estimateFailures, recoveries: stats.recoveries, recoveryFailures: stats.recoveryFailures,
        snapshots: {...stats.snapshots, rejected: {...stats.snapshots.rejected}},
      };
    },

    /** Refuses new calls, waits for the calls and loads under way (so not from inside a callback), then ends every session (and its engine, with `openEngine`). */
    async close() {
      closed = true;
      while (locks.size) await Promise.all([...locks.values()]);
      for (const id of [...entries.keys()]) {
        if (await quiet(drop(id))) stats.evictions++;
      }
    },
  };
  return api;
}
