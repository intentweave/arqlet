// A layout session in the write path (provisional, #252, ADR 0023 step W1): a writer keeps one engine session per view it
// precomputes, applies each change group as a patch and hands the views' scenes and lean snapshots, with the digest of the
// source graph, to the host's store. No new engine operation: `import`, the view's setup requests, `patch`, `export` with
// `omitSource` and `load`, and for properties `payload`, `change` and `content`, so it runs on every engine that has sessions
// (WASM, worker, native, backend). Pure: no I/O.
//
// Properties (#1221) are not read by the layout, so one session holds them: that of the first view. A group is applied to it
// last, so that a group another view refuses never reaches it and it is never loaded again.

const PAYLOAD_KEYS = ['set', 'unset', 'clear'];

/** A view's `limit` when it gives none: the engine's largest, so that nodes a later group adds are still shown. */
const LIMIT = 10000;

export function createWriteSession(engine, {views, store} = {}) {
  if (typeof engine?.openSession !== 'function') throw TypeError('createWriteSession needs an engine with resident sessions');
  if (typeof store !== 'function') throw TypeError('createWriteSession needs store: (version) => …');
  const names = Array.isArray(views) ? views.map(v => v?.name) : [];
  if (!names.length || new Set(names).size !== names.length || names.some(n => typeof n !== 'string' || !n)) {
    throw TypeError('views is a list of {name, limit?, options?, setup?} with distinct names');
  }

  let sessions = [];       // one engine session per view, in the order of `views`
  let states = [];         // the last engine answer of each: what the next request expects
  let contentRevision = null; // of the properties the first session holds; `null` while the writer has none
  let stored = null;       // the last version the store took
  let unstored = null;     // a version that was computed and not stored (`flush`)
  let broken = null;       // why the sessions no longer stand on `stored`
  let queue = Promise.resolve();
  // One operation at a time. An engine call that throws leaves the sessions in an unknown state.
  const serial = step => {
    const result = queue.then(step).catch(error => {
      broken = error?.message ?? String(error);
      return {ok: false, broken: true, error: broken};
    });
    queue = result;
    return result;
  };

  const closeAll = async () => {
    const open = sessions;
    sessions = [];
    states = [];
    stored = unstored = broken = contentRevision = null;
    for (const session of open) await session.close?.();
  };

  const expecting = state => ({expectedRevision: state.revision, expectedLayoutVersion: state.layoutVersion});

  // The record of view `i` after `answer`: the lean snapshot (whole for a bounded view) and the scene.
  const recordOf = async (i, answer) => {
    const exported = await sessions[i].run({op: 'export', omitSource: true});
    if (!exported.ok) throw Error(exported.error);
    if (!exported.sourceDigest || !answer.scene) throw Error(`The engine gave no ${answer.scene ? 'digest' : 'scene'} for view ${names[i]}`);
    return {digest: exported.sourceDigest, record: {view: names[i], snapshot: exported.snapshot, scene: answer.scene}};
  };

  const versionOf = (revision, baseRevision, digest, records, payload) => ({
    revision, baseRevision, digest, views: records,
    ...(payload ? {payload} : {}), ...(contentRevision === null ? {} : {contentRevision}),
  });

  const unknownPayload = payload => {
    const key = Object.keys(payload).find(k => !PAYLOAD_KEYS.includes(k));
    return key && {ok: false, refused: true, view: names[0], error: `A payload holds ${PAYLOAD_KEYS.join(', ')}, not ${key}`};
  };

  // The properties of the current version, as `resume` takes them.
  const contentOf = async () => {
    const answer = await sessions[0].run({op: 'content'});
    if (!answer.ok) throw Error(answer.error);
    return {contentRevision: answer.contentRevision, nodes: answer.nodes, edges: answer.edges};
  };

  const hand = async version => {
    unstored = version;
    try {
      await store(version, {source: () => sourceOf(0), content: contentOf});
    } catch (error) {
      return {ok: false, unstored: true, error: `The store failed: ${error?.message ?? error}`};
    }
    stored = version;
    unstored = null;
    return {ok: true, version};
  };

  // The source graph the session of view `i` holds (the whole graph of a bounded view).
  const sourceOf = async i => {
    const exported = await sessions[i].run({op: 'export'});
    if (!exported.ok) throw Error(exported.error);
    return exported.snapshot.fullGraph ?? exported.snapshot.sourceGraph;
  };

  const load = async (i, record, source, content) => {
    const {snapshot} = record;
    // A lean snapshot has `sourceGraph: null`.
    const lean = snapshot.sourceDigest !== undefined && snapshot.sourceGraph == null;
    const answer = await sessions[i].run({op: 'load', scene: false, snapshot, ...(lean ? {source} : {}), ...(content ? {content} : {})});
    if (answer.ok) states[i] = answer;
    return answer;
  };

  const refusal = () => {
    if (broken) return {ok: false, broken: true, error: `The writer must be resumed from a stored version: ${broken}`};
    if (unstored) return {ok: false, unstored: true, error: `Version ${unstored.revision} is not stored yet: call flush() or resume()`};
    if (!stored) return {ok: false, error: 'The writer has no version: call open() or resume()'};
    return null;
  };

  return {
    /** The revision of the last version the store took; `undefined` before one. */
    get revision() { return stored?.revision; },

    /** Imports `graph` into every view and stores the first version; `payload` gives its properties. */
    open(graph, {revision, payload} = {}) {
      return serial(async () => {
        if (revision === undefined) return {ok: false, error: 'open needs the revision of the graph'};
        await closeAll();
        const no = payload && unknownPayload(payload);
        if (no) return no;
        const made = [];
        for (const [i, {name, limit = LIMIT, options, setup = []}] of views.entries()) {
          sessions.push(await engine.openSession());
          let answer = await sessions[i].run({op: 'import', graph, limit, ...(options ? {options} : {})});
          for (const request of setup) {
            if (!answer.ok) break;
            answer = await sessions[i].run({...request, ...expecting(answer)});
          }
          if (!answer.ok) {
            await closeAll();
            return {ok: false, refused: true, view: name, error: answer.error};
          }
          states.push(answer);
          made.push(await recordOf(i, answer));
        }
        if (payload) {
          const answer = await sessions[0].run({op: 'payload', ...payload});
          if (!answer.ok) {
            await closeAll();
            return {ok: false, refused: true, view: names[0], error: answer.error};
          }
          contentRevision = answer.contentRevision;
        }
        return hand(versionOf(revision, null, made[0].digest, made.map(m => m.record), payload));
      });
    },

    /**
     * Applies one change group, `{revision, baseRevision, patch?, payload?}`, to every view and stores the new version.
     * `baseRevision` must be `revision` of the writer (`stale` otherwise). A refused group stores nothing and changes
     * neither a view nor the properties. A group without a patch lays out nothing: its version has the views of the last.
     */
    apply({revision, baseRevision, patch, payload} = {}) {
      return serial(async () => {
        const no = refusal() ?? (payload && unknownPayload(payload));
        if (no) return no;
        if (revision === undefined || !(patch || payload)) return {ok: false, error: 'A group is {revision, baseRevision, patch?, payload?}'};
        if (baseRevision !== stored.revision || revision === stored.revision) {
          return {ok: false, stale: true, error: `Stale or out-of-order group ${revision} on ${baseRevision}: the writer is at ${stored.revision}`};
        }
        if (!patch) {
          // No drawing: without it the engine would build the unchanged scene for the answer.
          const answer = await sessions[0].run({op: 'change', payload, scene: false});
          if (!answer.ok) return {ok: false, refused: true, view: names[0], error: answer.error};
          contentRevision = answer.contentRevision;
          return hand(versionOf(revision, baseRevision, stored.digest, stored.views, payload));
        }
        const made = [];
        const done = [];
        for (const i of [...names.keys()].slice(1).concat(0)) {
          const request = i === 0 && payload ? {op: 'change', patch, payload} : {op: 'patch', patch};
          const answer = await sessions[i].run({...request, ...expecting(states[i])});
          if (!answer.ok) {
            // This view is as it was. Put the ones before it back to the stored version, with the graph it still holds.
            if (done.length) {
              const source = await sourceOf(i);
              for (const j of done) {
                const back = await load(j, stored.views[j], source);
                if (!back.ok) throw Error(`View ${names[j]} could not be put back: ${back.error}`);
              }
            }
            return {ok: false, refused: true, view: names[i], error: answer.error};
          }
          states[i] = answer;
          if (request.payload) contentRevision = answer.contentRevision;
          made[i] = await recordOf(i, answer);
          done.push(i);
        }
        return hand(versionOf(revision, baseRevision, made[0].digest, made.map(m => m.record), payload));
      });
    },

    /** Calls the store again for the version a failed call left unstored. */
    flush() {
      return serial(async () => (unstored && !broken ? hand(unstored) : refusal() ?? {ok: true, version: stored}));
    },

    /**
     * Starts the writer from a stored version (no layout). `source` is the source graph of that version, as the store's
     * `source()` gave it: the engine checks it against the digest. A view whose snapshot is whole needs none. A version with
     * properties (`contentRevision`) also needs `content`, as the store's `content()` gave it for that version.
     */
    resume(version, {source, content} = {}) {
      return serial(async () => {
        await closeAll();
        const records = names.map(name => version?.views?.find(v => v.view === name));
        if (records.some(r => !r) || version.views.length !== names.length) {
          return {ok: false, error: `The version does not hold exactly the views ${names.join(', ')}`};
        }
        const properties = version.contentRevision ?? null;
        if (properties !== null && content?.contentRevision !== properties) {
          return {ok: false, error: `The version has properties: resume needs their content at content revision ${properties}`};
        }
        for (const [i, record] of records.entries()) {
          sessions.push(await engine.openSession());
          const answer = await load(i, record, source, i === 0 && properties !== null ? content : undefined);
          if (!answer.ok) {
            await closeAll();
            return {ok: false, view: names[i], error: answer.error};
          }
        }
        stored = {...version, views: records};
        contentRevision = properties;
        return {ok: true, version: stored};
      });
    },

    close() { return serial(async () => { await closeAll(); return {ok: true}; }); },
  };
}
