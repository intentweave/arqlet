// A cache of resident sessions, one per source, next to the host's database (provisional; #276, ADR 0023 addendum
// "An in-memory graph for views"). Pure: no I/O of its own; the host's `GraphSource` reads the database, the engine is
// the WASM engine or `@arqlet/node` (anything `createSession` takes with `openSession`).
//
// - one session per source, loaded on first use, kept under a byte budget (least recently used idle source goes first);
// - a new revision of the source is applied by `session.diff` (#277), or, where the session has no `diff` or the diff
//   cannot carry the change, by importing it again (the view state of that source starts over: reported as `import`);
// - every call for one source runs after the one before (the session is one writer); different sources run in parallel;
// - a failed refresh drops the source's session, so the next use loads it again (recovery is a reload, never a guess).
import {createSession as defaultCreateSession, MAX_VIEW_LIMIT} from './session.js';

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
 * `importLimit` and `importOptions` are those of `session.import`. `allowRollback` (default false): a source whose latest
 * revision is a lower number than the one held is applied too (a restored database); otherwise it is not applied (see
 * `how: 'behind'`). `layoutMode` (provisional, #294): `'onDemand'` (the default) puts each session in the engine's on-demand
 * layout mode: a refresh by `diff` updates the source graph at once and leaves the layout pending until something asks for
 * the view, so an idle source costs no layout (several revisions are laid out once). An engine without the mode is detected
 * and keeps laying out per patch; `'immediate'` opts out (a layout per patch, as before). `recovery` (provisional, #250, default
 true; `false` opts out, an object sets the session's `checkpoint`, `overhead`, `maxJournal` and `maxJournalBytes`): a source whose engine
 session was evicted (the host's byte limit, a restart) is reopened from the session's checkpoint and journal instead of being
 imported again, when the source's revision is still the one the session was imported from (the cache gives the session that
 graph from the source; the engine checks it against the checkpoint's digest); otherwise it is loaded again as before. `maxRounds`
 * (provisional, #278, default 8): how many demands of one `query`, `details` or `find` the cache satisfies before it gives up (error code
 * `demand`). `createSession` replaces the engine-client's (tests).
 */
export function createSourceCache({source, engine, openEngine, closeEngine, budgetBytes = Infinity, importLimit, importOptions, allowRollback = false, layoutMode = 'onDemand', maxRounds = 8, recovery = true, createSession = defaultCreateSession} = {}) {
  if (!source || typeof source.loadRevision !== 'function' || typeof source.latestRevision !== 'function') {
    throw TypeError('createSourceCache needs a source with latestRevision and loadRevision');
  }
  if (!engine && !openEngine) throw TypeError('createSourceCache needs an engine or openEngine');
  if (layoutMode !== 'onDemand' && layoutMode !== 'immediate') throw TypeError("layoutMode is 'onDemand' or 'immediate'");
  const recoveryOptions = recovery === false ? null : (recovery === true ? {} : recovery);
  const entries = new Map();   // sourceId -> {session, engine, revision, bounded, used, keys, touched, dropAfter}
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
  const stats = {loads: 0, refreshes: {diff: 0, import: 0, unchanged: 0, behind: 0}, evictions: 0, failures: 0, estimateFailures: 0, recoveries: 0, recoveryFailures: 0};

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

  const importInto = async (session, graph, payload) => {
    const imported = await session.import(graph, {...(importLimit !== undefined ? {limit: importLimit} : {}), ...(importOptions ? {options: importOptions} : {})});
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
  // A view that selects fewer nodes than the revision has: the engine's diff compares with the selection it kept, so a
  // bounded source is always refreshed by import.
  const isBounded = graph => graph.nodes.length > (importLimit ?? MAX_VIEW_LIMIT);

  const load = async (id, minRevision) => {
    const rev = await source.loadRevision(id);
    numeric(rev.revision, minRevision, id);
    refuseBelow(rev.revision, minRevision, id);
    let eng;
    let session;
    // The revision the session's import graph came from: what recovery can ask the source for (#250).
    const track = {revision: rev.revision};
    try {
      eng = openEngine ? await openEngine(id) : engine;
      session = createSession(eng, {resident: true, ...(recoveryOptions ? {recovery: {...recoveryOptions, keepSource: false,
        source: async () => {
          const latest = await source.loadRevision(id);
          if (latest.revision !== track.revision) throw fail('stale', `The source ${id} moved from revision ${track.revision} to ${latest.revision}`);
          return latest.graph;
        }}} : {})});
      // Feature detection (#294): a session or an engine without the mode keeps laying out per patch.
      if (layoutMode === 'onDemand' && typeof session.layoutMode === 'function' && !noLayoutMode.has(eng)) {
        const mode = await session.layoutMode('onDemand');
        if (!mode?.ok) {
          // Only an engine that does not know the operation is left alone; any other refusal is an error of the load.
          if (!/unsupported operation|unknown op/i.test(String(mode?.error))) throw fail('engine', `layoutMode failed: ${mode?.error ?? 'unknown'}`);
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
      const entry = {sourceId: id, session, engine: eng, revision: rev.revision, bounded: isBounded(rev.graph), used: ++tick, keys: new Map(), touched: false, dropAfter: false, track};
      entries.set(id, entry);
      await measure(id, session);
      stats.loads++;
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

  // Brings a resident source to the host's latest revision. Returns how: `diff`, `import`, `unchanged` or `behind`.
  const refresh = async (id, entry, minRevision) => {
    const rev = await source.loadRevision(id);
    if (rev.revision === entry.revision) { stats.refreshes.unchanged++; return 'unchanged'; }
    numeric(rev.revision, minRevision, id);
    // Checked before anything changes: a call that will be refused never moves the session.
    if (lags(rev.revision, entry.revision)) { stats.refreshes.behind++; return 'behind'; }
    refuseBelow(rev.revision, minRevision, id);
    let how = 'import';
    try {
      // Feature detection: a session or an engine without `diff` takes the revision as a new import.
      if (!entry.bounded && !isBounded(rev.graph) && typeof entry.session.diff === 'function' && !noDiff.has(entry.engine)) {
        const answer = await entry.session.diff(rev.graph, {payload: rev.payload, apply: true});
        if (!answer.ok) {
          if (/unsupported operation|unknown op/i.test(String(answer.error))) noDiff.add(entry.engine);
          // A refused diff changed nothing (all or nothing): the session stays as it was.
          else throw fail('engine', `diff refused: ${answer.error ?? 'unknown'}`, {refused: true});
        } else if (answer.empty || answer.applied) { how = 'diff'; entry.bounded = false; }
      }
      if (how === 'import') {
        entry.bounded = isBounded(rev.graph);
        entry.track.revision = rev.revision;
        await importInto(entry.session, rev.graph, rev.payload);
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
    if (!entry) entry = await load(id, minRevision);
    else {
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

    /** Read only: the budget, the bytes held, and per resident source its revision and bytes; counters of loads, refreshes, evictions, failures and estimates that failed (a conservative size was admitted). */
    stats() {
      return {
        budgetBytes, heldBytes: heldTotal(),
        sources: [...entries].map(([sourceId, e]) => ({sourceId, revision: e.revision, bytes: held.get(sourceId) ?? 0})),
        loads: stats.loads, refreshes: {...stats.refreshes}, evictions: stats.evictions, failures: stats.failures,
        estimateFailures: stats.estimateFailures, recoveries: stats.recoveries, recoveryFailures: stats.recoveryFailures,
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
