// A cache of resident sessions, one per source, next to the host's database (provisional; #276, ADR 0023 addendum
// "An in-memory graph for views"). Pure: no I/O of its own; the host's `GraphSource` reads the database, the engine is
// the WASM engine or `@arqlet/node` (anything `createSession` takes with `openSession`).
//
// - one session per source, loaded on first use, kept under a byte budget (least recently used idle source goes first);
// - a new revision of the source is applied by `session.diff` (#277), or, where the session has no `diff` or the diff
//   cannot carry the change, by importing it again (the view state of that source starts over: reported as `import`);
// - every call for one source runs after the one before (the session is one writer); different sources run in parallel;
// - a failed refresh drops the source's session, so the next use loads it again (recovery is a reload, never a guess).
import {createSession as defaultCreateSession} from './session.js';

const fail = (code, message, extra = {}) => Object.assign(new Error(message), {code, ...extra});

// `{nodes: {id: {key: value}}, edges}` as the `set` of a payload change; null when it holds nothing.
const setOf = payload => {
  const set = {};
  if (payload?.nodes && Object.keys(payload.nodes).length) set.nodes = payload.nodes;
  if (payload?.edges && Object.keys(payload.edges).length) set.edges = payload.edges;
  return Object.keys(set).length ? {set} : null;
};

/**
 * Creates the cache. `source` is the host's `GraphSource`. The engine is `engine` (shared by all sessions: `@arqlet/node`,
 * or one WASM engine) or `openEngine(sourceId)` (one per source, for example a worker; `closeEngine(engine)` ends it when
 * its source is evicted). `budgetBytes` bounds the estimated heap of all resident sources together (default: no bound).
 * `importLimit` and `importOptions` are those of `session.import`. `createSession` replaces the engine-client's (tests).
 */
export function createSourceCache({source, engine, openEngine, closeEngine, budgetBytes = Infinity, importLimit, importOptions, createSession = defaultCreateSession} = {}) {
  if (!source || typeof source.loadRevision !== 'function' || typeof source.latestRevision !== 'function') {
    throw TypeError('createSourceCache needs a source with latestRevision and loadRevision');
  }
  if (!engine && !openEngine) throw TypeError('createSourceCache needs an engine or openEngine');
  const entries = new Map();   // sourceId -> {session, engine, revision, bytes, used, keys}
  const held = new Map();      // sourceId -> bytes counted against the budget (an estimate while it loads, then measured)
  const pinned = new Set();    // sources inside `use`: never evicted
  const locks = new Map();
  let tick = 0;
  const stats = {loads: 0, refreshes: {diff: 0, import: 0, unchanged: 0}, evictions: 0, failures: 0};

  const exclusive = (id, fn) => {
    const run = (locks.get(id) ?? Promise.resolve()).then(fn);
    const tail = run.catch(() => {});
    locks.set(id, tail);
    tail.then(() => { if (locks.get(id) === tail) locks.delete(id); });
    return run;
  };
  const heldTotal = () => { let n = 0; for (const b of held.values()) n += b; return n; };

  const drop = async id => {
    const entry = entries.get(id);
    entries.delete(id);
    held.delete(id);
    if (!entry) return false;
    try { await entry.session.close(); } finally { if (openEngine) await closeEngine?.(entry.engine); }
    return true;
  };

  // Makes room for `need` more bytes by evicting idle sources, least recently used first.
  const admit = async (id, need) => {
    if (need > budgetBytes) throw fail('tooLarge', `Source ${id} needs about ${need} bytes, the budget is ${budgetBytes}`, {need});
    for (;;) {
      if (heldTotal() - (held.get(id) ?? 0) + need <= budgetBytes) { held.set(id, need); return; }
      const idle = [...entries].filter(([other]) => other !== id && !pinned.has(other)).sort((a, b) => a[1].used - b[1].used)[0];
      if (!idle) throw fail('budget', `No idle source to evict for ${id} (${need} bytes, budget ${budgetBytes})`, {need});
      // Under the other source's lock, so that a call that is running for it ends first.
      if (await exclusive(idle[0], () => pinned.has(idle[0]) ? false : drop(idle[0]))) stats.evictions++;
    }
  };

  const measure = async (id, session) => {
    const memory = await session.memory();
    if (memory.ok) held.set(id, memory.total);
    return memory.ok ? memory.total : held.get(id);
  };

  const checkMinimum = (revision, minRevision, id) => {
    if (minRevision !== undefined && !(revision >= minRevision)) {
      throw fail('stale', `The source ${id} has revision ${revision}, ${minRevision} was asked for`, {revision, minRevision});
    }
  };

  const importInto = async (session, graph, payload) => {
    const imported = await session.import(graph, {...(importLimit !== undefined ? {limit: importLimit} : {}), ...(importOptions ? {options: importOptions} : {})});
    if (!imported.ok) throw fail('engine', `import failed: ${imported.error ?? 'unknown'}`);
    const set = setOf(payload);
    if (set) {
      const answer = await session.payload(set);
      if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
    }
  };

  const load = async (id, minRevision) => {
    const rev = await source.loadRevision(id);
    checkMinimum(rev.revision, minRevision, id);
    const eng = openEngine ? await openEngine(id) : engine;
    const session = createSession(eng, {resident: true});
    try {
      // Admission by the estimated peak of the import, before it runs; after it the measured size counts.
      const estimate = await session.estimate({op: 'import', graph: rev.graph, ...(importLimit !== undefined ? {limit: importLimit} : {})});
      await admit(id, estimate.ok ? estimate.estimate.bytes : 0);
      await importInto(session, rev.graph, rev.payload);
      const entry = {session, engine: eng, revision: rev.revision, used: ++tick, keys: new Map()};
      entries.set(id, entry);
      await measure(id, session);
      stats.loads++;
      return entry;
    } catch (error) {
      stats.failures++;
      held.delete(id);
      entries.delete(id);
      try { await session.close(); } finally { if (openEngine) await closeEngine?.(eng); }
      throw error;
    }
  };

  // Brings a resident source to the host's latest revision. Returns how: `diff`, `import` or `unchanged`.
  const refresh = async (id, entry) => {
    const rev = await source.loadRevision(id);
    if (rev.revision === entry.revision) { stats.refreshes.unchanged++; return 'unchanged'; }
    let how = 'import';
    try {
      // Feature detection: a session without `diff` (before #277) takes the revision as a new import.
      if (typeof entry.session.diff === 'function') {
        const answer = await entry.session.diff(rev.graph, {payload: rev.payload, apply: true});
        if (!answer.ok) throw fail('engine', `diff failed: ${answer.error ?? 'unknown'}`);
        if (answer.empty || answer.applied) how = 'diff';
      }
      if (how === 'import') await importInto(entry.session, rev.graph, rev.payload);
      else if (rev.payload === undefined && entry.keys.size) await entry.session.release(['content']);
      if (how === 'import' || rev.payload === undefined) entry.keys.clear();
    } catch (error) {
      // The session may be half way: drop it, the next use loads the source again.
      stats.failures++;
      await drop(id);
      throw error;
    }
    entry.revision = rev.revision;
    stats.refreshes[how]++;
    await measure(id, entry.session);
    return how;
  };

  // The resident entry for `id`, loaded or refreshed as needed.
  const ensure = async (id, {minRevision, refresh: mode = 'ifStale'} = {}) => {
    let entry = entries.get(id);
    let how = entry ? null : 'load';
    if (!entry) entry = await load(id, minRevision);
    else if (mode !== 'never') {
      const latest = await source.latestRevision(id);
      how = latest !== entry.revision ? await refresh(id, entry) : 'unchanged';
    }
    checkMinimum(entry.revision, minRevision, id);
    entry.used = ++tick;
    return {entry, how};
  };

  // After growth, evict idle sources until the total fits again (the source in use stays).
  const shrink = async id => {
    while (heldTotal() > budgetBytes) {
      const idle = [...entries].filter(([other]) => other !== id && !pinned.has(other)).sort((a, b) => a[1].used - b[1].used)[0];
      if (!idle) return;
      if (await exclusive(idle[0], () => pinned.has(idle[0]) ? false : drop(idle[0]))) stats.evictions++;
    }
  };

  const api = {
    /**
     * Runs `fn(session, info)` on the source's session, after the calls before it for that source. The session is loaded on
     * first use and brought to the host's latest revision first (`refresh: 'never'` skips the check). `minRevision`
     * refuses (error code `stale`) an answer from a source that is behind. `info`: `{revision, how}` with `how` one of
     * `load`, `diff`, `import`, `unchanged` or null. Errors have a `code`: `stale`, `tooLarge`, `budget`, `engine`.
     */
    use(sourceId, fn, options = {}) {
      return exclusive(sourceId, async () => {
        pinned.add(sourceId);
        try {
          const {entry, how} = await ensure(sourceId, options);
          if (how && how !== 'unchanged') await shrink(sourceId);
          return await fn(entry.session, {revision: entry.revision, how});
        } finally {
          pinned.delete(sourceId);
        }
      });
    },

    /**
     * Provisional stand-in for the demand protocol (#278): loads `keys` of `ids` (`{nodes?: [id], edges?: [id]}`) through
     * `source.loadProperties(sourceId, revision, ids, keys)` into the session's content, only what is not loaded yet.
     * Properties belong to a revision: a refresh without new `payload` releases them. Resolves with the number loaded.
     */
    properties(sourceId, ids, keys, options = {}) {
      return api.use(sourceId, async (session, {revision}) => {
        if (typeof source.loadProperties !== 'function') throw fail('unsupported', 'The source has no loadProperties');
        const entry = entries.get(sourceId);
        const missing = {nodes: [], edges: []};
        for (const kind of ['nodes', 'edges']) {
          for (const id of ids[kind] ?? []) {
            if (keys.some(k => !entry.keys.get(`${kind}:${k}`)?.has(id))) missing[kind].push(id);
          }
        }
        const count = missing.nodes.length + missing.edges.length;
        if (!count) return 0;
        const loaded = await source.loadProperties(sourceId, revision, missing, keys);
        const set = setOf(loaded);
        if (set) {
          const answer = await session.payload(set);
          if (!answer.ok) throw fail('engine', `payload failed: ${answer.error ?? 'unknown'}`);
        }
        for (const kind of ['nodes', 'edges']) {
          for (const k of keys) {
            const have = entry.keys.get(`${kind}:${k}`) ?? new Set();
            for (const id of missing[kind]) have.add(id);
            entry.keys.set(`${kind}:${k}`, have);
          }
        }
        await measure(sourceId, session);
        return count;
      }, options);
    },

    /** Ends the source's session now (its memory comes back); the next use loads it again. Resolves whether one was resident. */
    evict(sourceId) {
      return exclusive(sourceId, async () => {
        const gone = await drop(sourceId);
        if (gone) stats.evictions++;
        return gone;
      });
    },

    /** Read only: the budget, the bytes held, and per resident source its revision and bytes; counters of loads, refreshes and evictions. */
    stats() {
      return {
        budgetBytes, heldBytes: heldTotal(),
        sources: [...entries].map(([sourceId, e]) => ({sourceId, revision: e.revision, bytes: held.get(sourceId) ?? 0})),
        loads: stats.loads, refreshes: {...stats.refreshes}, evictions: stats.evictions, failures: stats.failures,
      };
    },

    /** Ends every session (and its engine, with `openEngine`). */
    async close() {
      for (const id of [...entries.keys()]) await api.evict(id);
    },
  };
  return api;
}
