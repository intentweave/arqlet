import {showAllRequest} from './show-all.js';

// A headless view controller (provisional, request 31): what a user does between two scenes (opening and closing groups,
// paging through `+N more`, filtering, a path or a neighbourhood kept as the highlight, a step back and forward) on top of
// a layout session (`createSession`), with one state object and `subscribe`, so that a React binding is
// `useSyncExternalStore(controller.subscribe, controller.getState)` and nothing else. No DOM, no framework, no fetch:
// loading data, access control, presets and drawing stay with the host.
//
// The view's decisions are the engine's values (operations `intent` and `restore`): a step back restores the decisions
// before a change, in one engine step. The highlight is a read-only query (`trace`, `neighbourhood`) that is asked again
// after every change, so it stays on the view until it is cleared. Every step carries the difference between the scenes
// before and after it (`sceneDiff`), so every renderer can animate the same way.


/**
 * What changed between two scenes: nodes and routes added, removed, and changed (nodes moved or resized, routes with other
 * points), by id. Either scene may be null (everything added or removed).
 */
export function sceneDiff(before, after) {
  const byId = list => new Map((list ?? []).map(x => [x.id, x]));
  const compare = (a, b, same) => {
    const out = {added: [], removed: [], changed: []};
    for (const [id, x] of b) {
      const old = a.get(id);
      if (!old) out.added.push(id);
      else if (!same(old, x)) out.changed.push(id);
    }
    for (const id of a.keys()) if (!b.has(id)) out.removed.push(id);
    return out;
  };
  const sameBounds = (p, q) => p.bounds.x === q.bounds.x && p.bounds.y === q.bounds.y
    && p.bounds.width === q.bounds.width && p.bounds.height === q.bounds.height && !!p.collapsed === !!q.collapsed
    && p.propertyMode === q.propertyMode && samePropertyGeometry(p.propertyLines, q.propertyLines)
    && (!p.rows?.some(isPropertyRow) && !q.rows?.some(isPropertyRow) || samePropertyGeometry(p.rows, q.rows));
  const samePoints = (p, q) => p.points.length === q.points.length
    && p.points.every((pt, k) => pt.x === q.points[k].x && pt.y === q.points[k].y);
  return {
    nodes: compare(byId(before?.nodes), byId(after?.nodes), sameBounds),
    routes: compare(byId(before?.routes), byId(after?.routes), samePoints),
  };
}

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/**
 * Provisional (keyboard navigation): the node of `scene` that `direction` leads to from node `from`, or null; pure and
 * deterministic (ties by id). `left`, `right`, `up`, `down`: the nearest box whose centre lies that way (within a cone
 * of twice the main distance first, then anywhere that way), leaving out the node's own containers and contents;
 * `parent`; `child`: the first child in reading order (top to bottom, then left to right); `next`, `previous`: the
 * neighbouring sibling in reading order, wrapping; `out`, `in`: the nearest node a drawn edge leads to or comes from.
 * Without `from`, the first top-level node in reading order.
 */
export function navigateScene(scene, from, direction) {
  const nodes = scene?.nodes ?? [];
  const byId = new Map(nodes.map(n => [n.id, n]));
  const centre = n => ({x: n.bounds.x + n.bounds.width / 2, y: n.bounds.y + n.bounds.height / 2});
  const reading = (a, b) => a.bounds.y - b.bounds.y || a.bounds.x - b.bounds.x || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  const first = list => [...list].sort(reading)[0]?.id ?? null;
  const node = from ? byId.get(from) : null;
  if (!node) return first(nodes.filter(n => !n.parentId || !byId.has(n.parentId)));
  const nearest = (candidates, score) => {
    let best = null;
    let bestScore = Infinity;
    for (const c of candidates) {
      const s = score(c);
      if (s === null) continue;
      if (s < bestScore || (s === bestScore && c.id < best.id)) {
        best = c;
        bestScore = s;
      }
    }
    return best?.id ?? null;
  };
  const here = centre(node);
  switch (direction) {
    case 'parent':
      return node.parentId && byId.has(node.parentId) ? node.parentId : null;
    case 'child':
      return first(nodes.filter(n => n.parentId === node.id));
    case 'next':
    case 'previous': {
      const siblings = nodes.filter(n => (n.parentId ?? null) === (node.parentId ?? null)).sort(reading);
      if (siblings.length < 2) return null;
      const at = siblings.findIndex(n => n.id === node.id);
      const step = direction === 'next' ? 1 : siblings.length - 1;
      return siblings[(at + step) % siblings.length].id;
    }
    case 'out':
    case 'in': {
      const ends = new Set((scene.routes ?? [])
        .filter(r => (direction === 'out' ? r.source : r.target) === node.id)
        .map(r => (direction === 'out' ? r.target : r.source))
        .filter(id => id !== node.id && byId.has(id)));
      return nearest([...ends].map(id => byId.get(id)), c => {
        const p = centre(c);
        return (p.x - here.x) ** 2 + (p.y - here.y) ** 2;
      });
    }
    case 'left':
    case 'right':
    case 'up':
    case 'down': {
      // Not its own containers (they hold it) nor its contents (`child` goes there).
      const above = new Set();
      for (let at = node.parentId; at && byId.has(at) && !above.has(at); at = byId.get(at).parentId) above.add(at);
      const inside = c => {
        for (let at = c.parentId, steps = 0; at && steps <= nodes.length; at = byId.get(at)?.parentId, steps++) {
          if (at === node.id) return true;
        }
        return false;
      };
      const candidates = nodes.filter(c => c.id !== node.id && !above.has(c.id) && !inside(c));
      const axis = c => {
        const p = centre(c);
        const dx = p.x - here.x;
        const dy = p.y - here.y;
        const main = direction === 'right' ? dx : direction === 'left' ? -dx : direction === 'down' ? dy : -dy;
        const side = Math.abs(direction === 'left' || direction === 'right' ? dy : dx);
        return {main, side};
      };
      const inCone = nearest(candidates, c => {
        const {main, side} = axis(c);
        return main > 0 && side <= 2 * main ? main + 2 * side : null;
      });
      return inCone ?? nearest(candidates, c => {
        const {main, side} = axis(c);
        return main > 0 ? main + 2 * side : null;
      });
    }
    default:
      throw Error(`Unknown direction: ${direction}`);
  }
}

// The engine's compact bookmark (`compactBookmark`): `b1.` and base64url; the JSON form's text holds no `.`.
const compactText = /^b\d+\./;
const PROPERTY_ROW_PREFIX = 'arqlet:property:';
const PROPERTY_PADDING = 10;
const PROPERTY_HEADER_HEIGHT = 40;
const PROPERTY_LINE_HEIGHT = 16;
const PROPERTY_BOTTOM_PADDING = 10;

const samePropertyGeometry = (a, b) => {
  if (Object.is(a, b)) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object' || Array.isArray(a) !== Array.isArray(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every(key => Object.hasOwn(b, key) && samePropertyGeometry(a[key], b[key]));
};
const copySizes = sizes => Object.fromEntries(Object.entries(sizes ?? {}).map(([id, size]) => [id, {...size}]));
const copyRows = rows => Object.fromEntries(Object.entries(rows ?? {}).map(([id, list]) => [id, list.map(row => ({...row}))]));
const copyRevisions = revisions => ({...(revisions ?? {})});
const isPropertyRow = row => row.id.startsWith(PROPERTY_ROW_PREFIX);
const jsonText = value => {
  if (typeof value === 'string') return value;
  if (value === null || typeof value !== 'object') return String(value);
  return JSON.stringify(value);
};
const isPropertyNode = node => !node.container && !node.aggregate && node.kind !== 'rest' && node.kind !== 'attribute' && node.kind !== 'bus';
const visiblePropertyNodes = (scene, maxNodes) => (scene?.nodes ?? [])
  .filter(isPropertyNode)
  .slice(0, maxNodes);

function propertiesScene(scene, lines, mode) {
  if (!scene) return null;
  return {...scene, nodes: scene.nodes.map(node => {
    const propertyLines = lines.get(node.id);
    if (!propertyLines?.length || node.container || node.aggregate || node.kind === 'rest') return node;
    return {...node, propertyLines, propertyMode: mode};
  })};
}

/**
 * A bookmark as text for a URL (base64url of its JSON, UTF-8), and back. `decodeBookmark` throws on text that is not one.
 * This is the long form; `compactBookmark` of a view controller gives a short one, which `openBookmark` takes as text.
 */
export function encodeBookmark(bookmark) {
  const bytes = new TextEncoder().encode(JSON.stringify(bookmark));
  let binary = '';
  for (const b of bytes) binary += String.fromCharCode(b);
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

export function decodeBookmark(text) {
  if (compactText.test(text)) throw Error('A compact bookmark: open its text with openBookmark.');
  const base64 = text.replace(/-/g, '+').replace(/_/g, '/');
  const binary = atob(base64 + '='.repeat((4 - (base64.length % 4)) % 4));
  const bookmark = JSON.parse(new TextDecoder().decode(Uint8Array.from(binary, c => c.charCodeAt(0))));
  if (bookmark?.version !== 1 || typeof bookmark.intent !== 'object') throw Error('Not a view bookmark.');
  return bookmark;
}

/**
 * Creates a view controller on `session` (from `createSession`). `page` is how many children `showRest` reveals at a
 * time; `historyLimit` how many steps back are kept; with `scenes: false` the state carries no scene and no diff (a host
 * that draws from the snapshot itself saves the engine call); `detailLimit` caps the edge ids of a line's details.
 *
 * `refine` (provisional) is the second engine for refinement, typically another worker (`workerRefineRun`): a function
 * `(request, {onPublication, signal}) => Promise<answer>` that runs a refinement request on a snapshot the controller
 * sends and calls `onPublication(publication)` for every intermediate result of a progressive one. It runs beside the
 * interactive steps, never in their queue; `publicationInterval` (ms) throttles how often intermediate results are shown.
 *
 * `keepGeometry` (default true, provisional, #148): every step keeps the snapshots before and after it (`session.keep`),
 * so that `back` and `forward` restore the geometry as it was (`session.recall`) instead of laying the view out again;
 * only when a snapshot is no longer kept or the graph changed since is the view laid out again from the decisions
 * (the step's result then says `relaidOut: true`). With `false` only the decisions are kept, as before.
 *
 * `resolveDemand(demand) -> Promise` (provisional, #336): for a session in demand mode (#278), where `details` answers
 * `{ok: false, demand}` while the element's properties are not loaded. The host loads what the demand names (with
 * `createSourceCache`: `(demand) => cache.resolve(sourceId, demand)`); without it such an answer drops the selection, as
 * before. Then `select` publishes the structural details at once (from the snapshot and scene: `properties: 'loading'`),
 * resolves the demand (at most `demandRounds`, default 4), asks again and publishes the full details; a result for another
 * selection, revision or view is discarded. A failed resolution publishes the structural details with `properties: 'error'`
 * and `propertiesError`; the selection stays. `maxPrefetchIds` (default 500) bounds one prefetch; `prefetchDelay` (ms, default 150) debounces the prefetch of the element under
 * `hover`; `prefetchVisible` (default off, `true` or `{maxNodes: 200, batchSize: 50}`) loads the rows of the visible nodes
 * in batches after every scene. A prefetch asks the engine (`details`) which rows it would demand and resolves only those: a session with full content
 * never calls `resolveDemand`.
 */
export function createViewController(session, {page = 12, historyLimit = 50, scenes = true, detailLimit, refine: refineRun,
  publicationInterval = 120, keepGeometry = true, resolveDemand, demandRounds = 4, prefetchDelay = 150,
  prefetchVisible = false, maxPrefetchIds = 500, measureText, hoverPath: pathOf} = {}) {
  let state = Object.freeze({
    snapshot: null, scene: null, diff: null, busy: false, error: null,
    highlight: null, selection: null, details: null, hover: null, hoverPath: null, fullPath: null, search: null, focus: null, peek: null, refining: null, refined: null,
    properties: null, discarded: 0, hide: {}, canBack: false, backDepth: 0, canForward: false, backLabel: null, forwardLabel: null, steps: 0,
  });
  const listeners = new Set();
  const publish = patch => {
    state = Object.freeze({...state, ...patch});
    for (const listener of [...listeners]) listener();
  };
  let back = [];
  let forward = [];
  let queue = Promise.resolve();
  let generation = 0;
  let pending = 0;
  let propertiesConfig = null;
  let propertiesBase = null;
  let propertiesToken = 0;
  let propertyLines = new Map();
  let propertyBaseSizes = new Map();

  // Runs `step` after every step before it; a step queued before `cancel()` and not yet started is dropped.
  // `fresh`: the step starts a new chain (another view), not waiting for the steps before it, which no longer publish.
  const enqueue = (step, {fresh = false} = {}) => {
    if (fresh) {
      generation += 1;
      queue = Promise.resolve();
    }
    const mine = generation;
    pending += 1;
    if (!state.busy) publish({busy: true});
    const result = queue.then(async () => {
      if (mine !== generation) return {ok: false, cancelled: true};
      try {
        return await step(() => mine === generation);
      } catch (error) {
        publish({error: error.message ?? String(error)});
        return {ok: false, error: error.message ?? String(error)};
      }
    }).finally(() => {
      pending -= 1;
      if (pending === 0) publish({busy: false});
    });
    queue = result.catch(() => {});
    return result;
  };

  // The fingerprint of the graph (`digest`), for bookmarks; null when the engine does not answer it.
  const digest = async () => {
    const answer = await session.apply({op: 'digest'});
    return answer.ok ? answer.digest ?? null : null;
  };

  // The view's decisions as it was imported, which a compact bookmark is compared with: undefined until they are read,
  // null when unknown. They are read with the first change that reads the decisions anyway, or for a bookmark, so that no
  // step costs an engine call for them; `pristine` says whether the view then came from an import.
  let defaults;
  let pristine = null;
  const isPristine = snapshot => !!snapshot && (snapshot.layoutVersion ?? 0) === 0;
  // Another view: its defaults are read from it, if it is as an import left it (a snapshot that went through changes holds
  // decisions, which must stay in the bookmark).
  const newView = () => {
    prefetched.clear();
    detailsToken += 1;
    propertiesToken += 1;
    propertiesConfig = null;
    propertiesBase = null;
    propertyLines = new Map();
    propertyBaseSizes = new Map();
    propertyAppliedSizes.clear();
    propertyRowsApplied = null;
    propertyGeometryRevisions.clear();
    state = Object.freeze({...state, properties: null});
    defaults = undefined;
    pristine = isPristine(session.snapshot);
  };
  // `now` is the current intent, if the caller has read it.
  const readDefaults = async now => {
    if (defaults !== undefined) return;
    defaults = (pristine ?? isPristine(session.snapshot)) ? now ?? await intent() : null;
  };
  // Call before a change that may alter decisions, with the intent before it if the step has read it. Without it the
  // defaults stay unknown: a compact bookmark then keeps every decision.
  const beforeChange = async before => {
    if (before) await readDefaults(before);
    else if (defaults === undefined) defaults = null;
  };
  const withDefaults = request => (defaults ? {...request, defaults} : request);

  // The current snapshot kept by the session for `back` (#148): its mark, or null without it.
  const mark = async () => {
    if (!keepGeometry || typeof session.keep !== 'function') return null;
    const answer = await session.keep({limit: Math.min(historyLimit + 1, 1000)});
    return answer?.ok ? answer.mark : null;
  };
  const intent = async () => {
    const answer = await session.apply({op: 'intent'});
    if (!answer.ok) throw Error(answer.error ?? 'No intent');
    return answer.intent;
  };

  // What a bookmark keeps beside the decisions: the highlight's question (not its answer) and the selection.
  const marks = () => {
    const h = state.highlight;
    const highlight = h ? {kind: h.kind, ...(h.kind === 'trace' ? {from: h.from, to: h.to} : {nodeId: h.nodeId}),
      ...(h.init ? {init: h.init} : {})} : null;
    return {...(highlight ? {highlight} : {}), ...(state.selection ? {selection: state.selection} : {})};
  };

  // Asks the highlight's query again on the current view (its visible nodes and routes depend on what is open).
  const refreshHighlight = async highlight => {
    if (!highlight) return null;
    const answer = highlight.kind === 'trace'
      ? await session.trace(highlight.from, highlight.to, highlight.init)
      : await session.neighbourhood(highlight.nodeId, highlight.init);
    return answer.ok ? {...highlight, answer} : null;
  };

  // The details of the selection on the current view (the box that shows a node and the edges a line stands for depend on
  // what is open); null when the selection is gone (a drawn line the change removed).
  // Provisional (#350): an engine that has not made the first layout of a deferred import answers the details of a node without
  // its bounds and says `layoutPending`; a bounds-less answer would read as "hidden by a filter", so the layout is made (this
  // controller draws) and the details are asked again once.
  const askDetails = async (selection, round) => {
    const ask = () => session.details(selection, {...(detailLimit === undefined ? {} : {limit: detailLimit}),
      ...(round ? {round} : {})});
    const answer = await ask();
    if (!answer.ok || answer.layoutPending !== true || typeof session.layout !== 'function') return answer;
    const laid = await session.layout();
    return laid?.ok ? ask() : answer;
  };

  // Provisional (#336): what is known of the selection while its properties load: the scene's node or line when it is drawn
  // (id, kind, label, box, source and target), else for a node the search's match (kind, label, containers, the box that shows
  // it), else the id alone. A resident session keeps no graph on this side, so nothing here reads it; the edge counts and the
  // properties come with the full details.
  const structuralOf = async (selection, scene = state.scene) => {
    const base = {ok: true, structural: true, properties: 'loading'};
    if (selection.edgeId !== undefined) {
      const r = scene?.routes.find(x => x.id === selection.edgeId);
      return {...base, edge: {id: selection.edgeId, ...(r ? {kind: r.kind, source: r.source, target: r.target} : {}), properties: {}}};
    }
    const id = selection.nodeId;
    const n = scene?.nodes.find(x => x.id === id);
    if (n) {
      return {...base, node: {id, kind: n.kind, label: n.label ?? id, shownAs: id, bounds: n.bounds ?? null,
        collapsed: n.collapsed ?? false, properties: {}}};
    }
    // Not drawn: the search is by label or id (a substring), so the exact id is picked from its matches; a miss leaves the fields out.
    const found = await session.find(id, {limit: 200}).catch(() => null);
    const m = found?.ok ? found.matches.find(x => x.id === id) : null;
    return {...base, node: {id, ...(m ? {kind: m.kind, label: m.label, parents: m.parents, shownAs: m.shownAs ?? null} : {}), properties: {}}};
  };

  // The demands the structural details wait for, by details object (read after the details are published).
  const waiting = new WeakMap();
  let detailsToken = 0;
  const elementKey = t => (t.edgeId !== undefined ? `e:${t.edgeId}` : `n:${t.nodeId}`);

  // The details of the selection on the current view, or null when it is gone. On a demand answer with `resolveDemand`:
  // the structural details, marked `properties: 'loading'`; the caller starts `loadDetails` after publishing them.
  const detailsOf = async (selection, scene = state.scene) => {
    if (!selection) return null;
    const answer = await askDetails(selection);
    if (answer.ok) return answer;
    if (!answer.demand || typeof resolveDemand !== 'function') return null;
    const structural = await structuralOf(selection, scene);
    waiting.set(structural, answer.demand);
    return structural;
  };

  // Resolves the demand of the selection's details in the background and publishes the full details, unless the selection or
  // the view changed meanwhile (then nothing is published and the result is `{ok: false, cancelled: true}`, never an error).
  // A revision that moved meanwhile (the host's cache refreshed the session) asks the details again, so that the panel never
  // stays at 'loading'. Never rejects. Resolves with the details; `whenLoaded()` hands out the load under way.
  let loading = Promise.resolve(null);
  const loadDetails = (selection, demand) => (loading = (async () => {
    const token = ++detailsToken;
    const revision = session.snapshot?.revision;
    const mine = generation;
    const wanted = () => token === detailsToken && mine === generation && same(state.selection, selection);
    const live = () => wanted() && session.snapshot?.revision === revision;
    const cancelled = {ok: false, cancelled: true};
    // The revision moved: ask again (a demand starts a new load that this one hands over to).
    const again = async () => {
      const details = await detailsOf(selection);
      if (!wanted()) return cancelled;
      publish({details, selection: details ? selection : null});
      return (resume(details) ?? details) ?? cancelled;
    };
    try {
      for (let rounds = 0; ; rounds++) {
        if (rounds >= demandRounds) throw Error(`The engine still asked for properties after ${demandRounds} rounds`);
        await resolveDemand(demand);
        if (!live()) return wanted() ? again() : cancelled;
        const answer = await askDetails(selection, demand.round);
        if (!live()) return wanted() ? again() : cancelled;
        if (answer.ok) {
          publish({details: answer, error: null});
          return answer;
        }
        if (!answer.demand) {
          publish({details: null, selection: null});
          return answer;
        }
        demand = answer.demand;
      }
    } catch (error) {
      if (!wanted()) return cancelled;
      const failed = {...state.details, properties: 'error', propertiesError: error?.message ?? String(error)};
      publish({details: failed});
      return failed;
    }
  })());
  // After details were published: starts the load they wait for.
  const resume = details => {
    const demand = details && waiting.get(details);
    return demand ? loadDetails(state.selection, demand) : null;
  };

  // Provisional (#336): loads the rows of elements ahead of a selection, only those the engine reports as not loaded (it
  // answers a demand for them; a session with full content never does, so `resolveDemand` is not called), once per view and
  // revision; a failure is forgotten, so that a later attempt asks again. At most `maxPrefetchIds` ids per call.
  const prefetched = new Set();
  let prefetchRevision;
  const prefetch = async ({nodeIds = [], edgeIds = []}) => {
    if (typeof resolveDemand !== 'function') return {ok: false, unsupported: true};
    const revision = session.snapshot?.revision;
    if (revision !== prefetchRevision) { prefetched.clear(); prefetchRevision = revision; }
    const targets = [...nodeIds.map(id => ({nodeId: id})), ...edgeIds.map(id => ({edgeId: id}))]
      .slice(0, maxPrefetchIds).filter(t => !prefetched.has(elementKey(t)));
    if (!targets.length) return {ok: true, loaded: 0};
    const mine = generation;
    const keys = targets.map(elementKey);
    keys.forEach(k => prefetched.add(k));
    try {
      const rows = {nodes: [], edges: []};
      for (const t of targets) {
        const answer = await askDetails(t);
        if (answer.demand) {
          rows.nodes.push(...answer.demand.rows.nodes);
          rows.edges.push(...answer.demand.rows.edges);
        }
      }
      const count = rows.nodes.length + rows.edges.length;
      if (!count) return {ok: true, loaded: 0};
      await resolveDemand({columns: [], rows, round: 0});
      return {ok: true, loaded: count};
    } catch (error) {
      if (mine === generation && prefetchRevision === revision) keys.forEach(k => prefetched.delete(k));
      return {ok: false, error: error?.message ?? String(error)};
    }
  };
  const visibleOptions = prefetchVisible ? {maxNodes: 200, batchSize: 50, ...(prefetchVisible === true ? {} : prefetchVisible)} : null;
  const prefetchScene = async scene => {
    if (!visibleOptions || typeof resolveDemand !== 'function' || !scene) return;
    const mine = generation;
    const ids = scene.nodes.slice(0, visibleOptions.maxNodes).map(n => n.id);
    for (let i = 0; i < ids.length && mine === generation; i += visibleOptions.batchSize) {
      await prefetch({nodeIds: ids.slice(i, i + visibleOptions.batchSize)});
    }
  };

  const graphNodes = snapshot => snapshot?.fullGraph?.nodes ?? snapshot?.sourceGraph?.nodes ?? snapshot?.graph?.nodes ?? [];
  const capturePropertiesBase = snapshot => {
    const knownIds = new Set(graphNodes(snapshot).map(node => node.id));
    propertiesBase = {
      bounds: copySizes(snapshot.boxes),
      options: snapshot.options ?? {},
      nodeSizes: copySizes(snapshot.options?.nodeSizes),
      nodeRows: copyRows(snapshot.options?.nodeRows),
      geometryRevisions: copyRevisions(snapshot.options?.geometryRevisions),
      knownIds,
      revision: snapshot.revision,
    };
    propertyBaseSizes = new Map();
    propertyGeometryRevisions = new Map(Object.entries(propertiesBase.geometryRevisions));
  };
  let propertyGeometryRevisions = new Map();
  let propertyRowsApplied = null;
  const syncPropertiesBase = snapshot => {
    if (!propertiesBase) { capturePropertiesBase(snapshot); return; }
    const knownIds = new Set(graphNodes(snapshot).map(node => node.id));
    for (const id of propertiesBase.knownIds) if (!knownIds.has(id)) {
      delete propertiesBase.nodeSizes[id];
      delete propertiesBase.nodeRows[id];
      delete propertiesBase.geometryRevisions[id];
      propertyBaseSizes.delete(id);
      propertyGeometryRevisions.delete(id);
      propertyLines.delete(id);
      propertyAppliedSizes.delete(id);
    }
    for (const id of knownIds) if (!propertiesBase.knownIds.has(id)) {
      const size = snapshot.options?.nodeSizes?.[id];
      if (size) propertiesBase.nodeSizes[id] = {...size};
      const rows = (snapshot.options?.nodeRows?.[id] ?? []).filter(row => !isPropertyRow(row));
      if (rows.length) propertiesBase.nodeRows[id] = rows.map(row => ({...row}));
      else delete propertiesBase.nodeRows[id];
      const revision = snapshot.options?.geometryRevisions?.[id];
      if (revision !== undefined) {
        propertiesBase.geometryRevisions[id] = revision;
        propertyGeometryRevisions.set(id, revision);
      }
    }
    propertiesBase.knownIds = knownIds;
    propertiesBase.mark = null;
    propertiesBase.revision = snapshot.revision;
  };
  const ensurePropertiesBase = async (token, expected) => {
    const current = () => token === propertiesToken && session.snapshot?.revision === expected?.revision
      && (session.snapshot?.layoutVersion ?? 0) === (expected?.layoutVersion ?? 0);
    if (!current()) return {ok: false, stale: true};
    if (propertiesBase && propertiesBase.revision === expected?.revision) return {ok: true};
    const snapshot = await session.exportSnapshot();
    if (!current() || snapshot?.revision !== expected?.revision
      || (snapshot?.layoutVersion ?? 0) !== (expected?.layoutVersion ?? 0)) return {ok: false, stale: true};
    if (!snapshot?.graph) return {ok: false, error: 'showProperties needs an imported session.'};
    const first = !propertiesBase;
    syncPropertiesBase(snapshot);
    if (first) {
      const before = await intent();
      if (!current()) return {ok: false, stale: true};
      const kept = typeof session.keep === 'function' ? await session.keep({limit: Math.max(1, Math.min(historyLimit + 1, 1000))}) : null;
      if (!current()) return {ok: false, stale: true};
      propertiesBase.intent = before;
      propertiesBase.mark = kept?.ok ? kept.mark : null;
      propertiesBase.steps = state.steps;
    }
    return {ok: true};
  };
  const publicProperties = (config, stats = {}) => config && ({
    keys: config.keys,
    mode: config.mode,
    maxNodes: config.maxNodes,
    ...(config.maxProperties !== undefined ? {maxProperties: config.maxProperties} : {}),
    ...(config.maxLines !== undefined ? {maxLines: config.maxLines} : {}),
    shownLines: stats.shownLines ?? 0,
    omittedLines: stats.omittedLines ?? 0,
    omittedNodes: stats.omittedNodes ?? 0,
  });
  const normalizeProperties = config => {
    if (!config || !['inside', 'grow', 'rows'].includes(config.mode)) throw Error('showProperties needs mode "inside", "grow" or "rows".');
    if (config.keys !== 'all' && (!Array.isArray(config.keys) || !config.keys.length)) throw Error('showProperties keys must be a non-empty array or "all".');
    const keys = config.keys === 'all' ? 'all' : [...new Set(config.keys)];
    if (keys !== 'all' && keys.some(key => typeof key !== 'string' || !key.length)) throw Error('showProperties keys must be non-empty strings or "all".');
    const maxNodes = config.maxNodes ?? 200;
    const maxProperties = config.maxProperties;
    const maxLines = config.maxLines;
    for (const [name, value] of [['maxNodes', maxNodes], ['maxProperties', maxProperties], ['maxLines', maxLines]]) {
      if (value !== undefined && (!Number.isSafeInteger(value) || value < (name === 'maxNodes' ? 1 : 0))) throw Error(`${name} must be a non-negative whole number (maxNodes must be positive).`);
    }
    if (config.format !== undefined && typeof config.format !== 'function') throw Error('showProperties format must be a function.');
    if (config.mode === 'grow' && typeof measureText !== 'function') throw Error('showProperties mode "grow" needs the measureText callback.');
    return {...config, keys, maxNodes, ...(maxProperties !== undefined ? {maxProperties} : {}), ...(maxLines !== undefined ? {maxLines} : {})};
  };
  const propertyContent = async (config, scene, token, expected = session.snapshot) => {
    if (config.mode !== 'inside') {
      const base = await ensurePropertiesBase(token, expected);
      if (!base.ok) return base;
    }
    if (token !== propertiesToken) return {ok: false, stale: true};
    const nodes = visiblePropertyNodes(scene, config.maxNodes);
    const ids = nodes.map(node => node.id);
    const omittedNodes = Math.max(0, (scene?.nodes ?? []).filter(isPropertyNode).length - nodes.length);
    if (!ids.length) return {ok: true, lines: new Map(), nodes, shownLines: 0, omittedLines: 0, omittedNodes};
    const options = {nodeIds: ids, ...(config.keys === 'all' ? {} : {keys: config.keys})};
    const current = () => token === propertiesToken && session.snapshot?.revision === expected?.revision
      && (session.snapshot?.layoutVersion ?? 0) === (expected?.layoutVersion ?? 0);
    if (!current()) return {ok: false, stale: true};
    let after = await session.content(options);
    let resolved;
    for (let round = 0; !after?.ok && after?.demand; round += 1) {
      if (round >= demandRounds) return {ok: false, error: `The engine still asked for properties after ${demandRounds} rounds.`};
      if (typeof resolveDemand !== 'function') return {ok: false, unsupported: true, error: 'showProperties in demand mode needs resolveDemand.'};
      if (!current()) return {ok: false, stale: true};
      resolved = await resolveDemand(after.demand);
      if (resolved?.ok === false) return {ok: false, error: resolved.error ?? 'The property demand was refused.'};
      if (!current()) return {ok: false, stale: true};
      after = await session.content({...options, round: after.demand.round});
      if (resolved?.contentRevision !== undefined && after?.contentRevision !== undefined
        && resolved.contentRevision !== after.contentRevision) return {ok: false, stale: true};
    }
    if (!after?.ok) return {ok: false, error: after?.error ?? 'showProperties needs readable session content.'};
    if (!current()) return {ok: false, stale: true};
    const lines = new Map();
    let shown = 0;
    let omittedLines = 0;
    for (const node of nodes) {
      const values = after.nodes?.[node.id] ?? {};
      let names = config.keys === 'all' ? Object.keys(values).sort() : config.keys;
      const present = names.filter(key => Object.hasOwn(values, key));
      if (config.maxProperties !== undefined && present.length > config.maxProperties) {
        omittedLines += present.length - config.maxProperties;
        names = present.slice(0, config.maxProperties);
      }
      const made = [];
      for (const key of names) {
        if (!Object.hasOwn(values, key)) continue;
        if (config.maxLines !== undefined && shown >= config.maxLines) {
          omittedLines += 1;
          continue;
        }
        const value = values[key];
        const text = config.format ? config.format(key, value, node) : `${key}: ${jsonText(value)}`;
        if (text == null) continue;
        made.push({key, text: String(text)});
        shown += 1;
      }
      if (made.length) lines.set(node.id, made);
    }
    return {ok: true, lines, nodes, shownLines: shown, omittedLines, omittedNodes, contentRevision: after.contentRevision};
  };
  const propertyRows = async (nodes, lines, current) => {
    const rows = copyRows(propertiesBase.nodeRows);
    for (const node of nodes) {
      const content = lines.get(node.id) ?? [];
      if (!content.length) continue;
      const existing = rows[node.id] ?? [];
      const used = new Set(existing.map(row => row.id));
      const output = [...existing];
      const measureRow = async label => {
        const measured = typeof measureText === 'function'
          ? await measureText([label], node)
          : {width: label.length * 7, height: PROPERTY_LINE_HEIGHT};
        if (!current()) return null;
        const width = Number(measured?.width);
        const height = Number(measured?.height ?? PROPERTY_LINE_HEIGHT);
        if (!(Number.isFinite(width) && width > 0 && Number.isFinite(height) && height > 0)) {
          throw Error(`measureText must return positive finite width and height for ${node.id}.`);
        }
        return {width: Math.ceil(width), height: Math.ceil(height)};
      };
      // The SVG row renderer treats the first row as the node heading. Without an authored row, keep the node's
      // identity visible before appending the requested properties.
      if (!output.length) {
        const id = `${PROPERTY_ROW_PREFIX}title`;
        used.add(id);
        const size = await measureRow(node.label ?? node.id);
        if (!size) return {ok: false, stale: true};
        output.push({id, label: node.label ?? node.id, ...size});
      }
      for (const line of content) {
        const stem = `${PROPERTY_ROW_PREFIX}${line.key}`;
        let id = stem, suffix = 1;
        while (used.has(id)) id = `${stem}:${++suffix}`;
        used.add(id);
        const size = await measureRow(line.text);
        if (!size) return {ok: false, stale: true};
        output.push({id, label: line.text, ...size});
      }
      rows[node.id] = output;
    }
    return {ok: true, rows};
  };
  const propertyMeasurements = async (nodes, lines, current) => {
    const measurements = {};
    const sizes = new Map();
    const baseSizes = new Map(propertyBaseSizes);
    const geometryRevisions = new Map(propertyGeometryRevisions);
    let sizeSnapshot;
    for (const node of nodes) {
      const appliedSize = propertyAppliedSizes.get(node.id);
      if (appliedSize && (node.bounds.width !== appliedSize.width || node.bounds.height !== appliedSize.height)) {
        // Bounds can be expanded by the engine (for example after a shape change). Only an actual change to
        // the size option transfers ownership to the host; resolved bounds are not evidence of an external resize.
        sizeSnapshot ??= session.snapshot?.graph ? session.snapshot : await session.exportSnapshot();
        if (!current()) return {ok: false, stale: true};
        const authored = sizeSnapshot?.options?.nodeSizes?.[node.id];
        if (!samePropertyGeometry(authored, appliedSize)) {
          baseSizes.set(node.id, {width: node.bounds.width, height: node.bounds.height});
          if (authored) propertiesBase.nodeSizes[node.id] = {...authored};
          else delete propertiesBase.nodeSizes[node.id];
        }
      }
      if (!baseSizes.has(node.id)) {
        const bounds = propertiesBase.bounds[node.id] ?? node.bounds;
        const authored = propertiesBase.nodeSizes[node.id];
        baseSizes.set(node.id, {width: Math.max(authored?.width ?? 0, bounds.width), height: Math.max(authored?.height ?? 0, bounds.height)});
      }
      const base = baseSizes.get(node.id);
      const content = lines.get(node.id) ?? [];
      if (content.length && propertiesBase.nodeRows[node.id]?.length) {
        return {ok: false, unsupported: true, error: `showProperties mode "grow" cannot resize ${node.id} because it already has authored rows; use mode "rows".`};
      }
      let width = base.width, height = base.height;
      if (content.length) {
        const measured = await measureText(content.map(line => line.text), node);
        if (!current()) return {ok: false, stale: true};
        const textWidth = Number(measured?.width);
        const textHeight = Number(measured?.height ?? content.length * PROPERTY_LINE_HEIGHT);
        if (!(Number.isFinite(textWidth) && textWidth > 0 && Number.isFinite(textHeight) && textHeight > 0)) {
          return {ok: false, error: `measureText must return positive finite width and height for ${node.id}.`};
        }
        width = Math.max(width, Math.ceil(textWidth + 2 * PROPERTY_PADDING));
        height = Math.max(height, Math.ceil(PROPERTY_HEADER_HEIGHT + textHeight + PROPERTY_BOTTOM_PADDING));
      }
      if (node.shape === 'circle' && content.length) {
        const diameter = Math.ceil(Math.hypot(width, height));
        width = Math.max(base.width, diameter);
        height = Math.max(base.height, diameter);
      } else if (node.shape === 'square') {
        width = height = Math.max(width, height);
      }
      const prior = propertyAppliedSizes.get(node.id);
      if (content.length === 0 && !prior) continue;
      if (prior && prior.width === width && prior.height === height) continue;
      if (!prior && width === base.width && height === base.height) continue;
      const geometryRevision = Math.max(propertiesBase.geometryRevisions[node.id] ?? 0, geometryRevisions.get(node.id) ?? 0) + 1;
      geometryRevisions.set(node.id, geometryRevision);
      measurements[node.id] = {contour: node.shape === 'circle'
        ? {kind: 'circle', diameter: Math.max(width, height)}
        : {kind: 'rect', width, height}, geometryRevision};
      sizes.set(node.id, {width, height});
    }
    if (!current()) return {ok: false, stale: true};
    return {ok: true, measurements, sizes, baseSizes, geometryRevisions};
  };
  // Restore only geometry still owned by this feature. A host edit of another node (or of an owned size) wins.
  const propertyRestoreOptions = async current => {
    const snapshot = session.snapshot?.graph ? session.snapshot : await session.exportSnapshot();
    if (!current()) return {ok: false, stale: true};
    const options = snapshot?.options ?? {};
    const nodeSizes = copySizes(options.nodeSizes), nodeRows = copyRows(options.nodeRows);
    const geometryRevisions = copyRevisions(options.geometryRevisions);
    for (const [id, size] of propertyAppliedSizes) {
      if (!samePropertyGeometry(nodeSizes[id], size)) continue;
      if (propertiesBase.nodeSizes[id]) nodeSizes[id] = {...propertiesBase.nodeSizes[id]};
      else delete nodeSizes[id];
    }
    for (const [id, rows] of Object.entries(propertyRowsApplied ?? {})) {
      if (samePropertyGeometry(rows, propertiesBase.nodeRows[id]) || !samePropertyGeometry(nodeRows[id], rows)) continue;
      if (propertiesBase.nodeRows[id]) nodeRows[id] = copyRows({[id]: propertiesBase.nodeRows[id]})[id];
      else delete nodeRows[id];
    }
    for (const [id, revision] of propertyGeometryRevisions) geometryRevisions[id] = Math.max(geometryRevisions[id] ?? 0, revision);
    return {ok: true, options: {nodeSizes, nodeRows, geometryRevisions}, existing: options};
  };
  const restorePropertyGeometry = async current => {
    if (!current()) return {ok: false, stale: true};
    if (!propertiesBase) return {ok: true, unchanged: true};
    const plan = await propertyRestoreOptions(current);
    if (!plan.ok) return plan;
    const changed = Object.entries(plan.options).some(([key, value]) => !samePropertyGeometry(value, plan.existing[key] ?? {}));
    if (!changed) {
      propertyAppliedSizes.clear();
      propertyRowsApplied = null;
      return {ok: true, unchanged: true};
    }
    // An organic warm start can drift even after restoring the old sizes. Reuse its exact earlier geometry when no
    // source/view decisions changed; recall keeps content and the change log and advances the stale-result gate.
    if (propertiesBase.mark != null && propertiesBase.steps === state.steps) {
      const now = await intent();
      if (!current()) return {ok: false, stale: true};
      const decisions = value => { const {nodeSizes, ...rest} = value; return rest; };
      const geometryOptions = value => {
        const {configId, geometryRevisions, ...rest} = value;
        return {...rest, nodeSizes: rest.nodeSizes ?? {}, nodeRows: rest.nodeRows ?? {}};
      };
      const restoredOptions = {...plan.existing, ...plan.options};
      if (samePropertyGeometry(decisions(now), decisions(propertiesBase.intent))
        && samePropertyGeometry(geometryOptions(restoredOptions), geometryOptions(propertiesBase.options))) {
        const recalled = await session.recall(propertiesBase.mark);
        if (!current()) return {ok: false, stale: true};
        if (recalled.ok) {
          const revisions = plan.options.geometryRevisions;
          // Revision-only changes are metadata in the engine, so no second layout or routing pass is performed.
          const updated = samePropertyGeometry(revisions, propertiesBase.geometryRevisions) ? recalled
            : await session.apply({op: 'configure', options: {geometryRevisions: revisions, configId: propertiesBase.options.configId ?? null}});
          if (!updated.ok || !current()) return updated.ok ? {ok: false, stale: true} : updated;
          propertyAppliedSizes.clear();
          propertyRowsApplied = null;
          propertyGeometryRevisions = new Map(Object.entries(revisions));
          return updated;
        }
      }
    }
    const result = changed ? await session.apply({op: 'configure', options: plan.options}) : {ok: true, unchanged: true};
    if (result.ok && current()) {
      propertyAppliedSizes.clear();
      propertyRowsApplied = null;
      propertyGeometryRevisions = new Map(Object.entries(plan.options.geometryRevisions));
    }
    return result;
  };
  const propertyAppliedSizes = new Map();
  const publishPropertyScene = async (scene, config, lines, stats, current) => {
    const raw = scene ?? (scenes ? await session.scene() : null);
    if (!current()) return {ok: false, cancelled: true};
    propertyLines = lines;
    const rendered = config?.mode === 'inside' || config?.mode === 'grow'
      ? propertiesScene(raw, lines, config.mode) : raw;
    const details = await detailsOf(state.selection, raw);
    if (!current()) return {ok: false, cancelled: true};
    publish({snapshot: session.snapshot, scene: rendered, diff: scenes ? sceneDiff(state.scene, rendered) : null,
      details, selection: details ? state.selection : null, properties: publicProperties(config, stats), error: null});
    resume(details);
    return {ok: true, snapshot: session.snapshot, scene: rendered};
  };
  const appliedPropertyMode = () => propertyRowsApplied ? 'rows' : propertyAppliedSizes.size ? 'grow' : 'inside';
  const applyProperties = async (config, data, current) => {
    const previousMode = appliedPropertyMode();
    if (!data.ok) return data;
    if (!current()) return {ok: false, cancelled: true};
    const expected = session.snapshot;
    const freshView = () => current() && session.snapshot?.revision === expected?.revision
      && (session.snapshot?.layoutVersion ?? 0) === (expected?.layoutVersion ?? 0);
    const freshContent = async () => {
      if (!freshView()) return false;
      if (data.contentRevision === undefined) return true;
      const stamp = await session.content({nodeIds: [], keys: []});
      return freshView() && stamp.ok && stamp.contentRevision === data.contentRevision;
    };
    if (!await freshContent()) return {ok: false, stale: true};
    const raw = state.scene ? await session.scene() : null;
    const nodes = data.nodes;
    if (config.mode === 'inside') {
      if (previousMode === 'grow' || previousMode === 'rows') {
        const restored = await restorePropertyGeometry(current);
        if (!restored.ok) return restored;
      }
      return publishPropertyScene(null, config, data.lines, data, current);
    }
    if (config.mode === 'rows') {
      const made = await propertyRows(nodes, data.lines, freshView);
      if (!made.ok) return made;
      const restored = await propertyRestoreOptions(current);
      if (!restored.ok) return restored;
      const rows = restored.options.nodeRows, owned = {};
      for (const node of nodes) if (data.lines.get(node.id)?.length) {
        rows[node.id] = made.rows[node.id];
        owned[node.id] = made.rows[node.id];
      }
      if (!samePropertyGeometry(rows, restored.existing.nodeRows ?? {}) || previousMode === 'grow') {
        if (!await freshContent()) return {ok: false, stale: true};
        const result = await session.apply({op: 'configure', options: {...restored.options, nodeRows: rows}});
        if (!result.ok || !current()) return result.ok ? {ok: false, stale: true} : result;
      }
      propertyAppliedSizes.clear();
      propertyGeometryRevisions = new Map(Object.entries(restored.options.geometryRevisions));
      propertyRowsApplied = owned;
      return publishPropertyScene(null, config, data.lines, data, current);
    }
    const plan = await propertyMeasurements(nodes, data.lines, freshView);
    if (!plan.ok) return plan;
    if (!await freshContent()) return {ok: false, stale: true};
    if (previousMode === 'rows') {
      const restored = await propertyRestoreOptions(current);
      if (!restored.ok) return restored;
      for (const [id, size] of plan.sizes) restored.options.nodeSizes[id] = size;
      for (const [id, revision] of plan.geometryRevisions) restored.options.geometryRevisions[id] = revision;
      const result = await session.apply({op: 'configure', options: restored.options});
      if (!result.ok || !current()) return result.ok ? {ok: false, stale: true} : result;
      propertyRowsApplied = null;
      propertyAppliedSizes.clear();
      for (const [id, size] of plan.sizes) propertyAppliedSizes.set(id, size);
    } else if (Object.keys(plan.measurements).length) {
      if (!current()) return {ok: false, cancelled: true};
      const result = await session.apply({op: 'measure', measurements: plan.measurements});
      if (!result.ok || !current()) return result.ok ? {ok: false, stale: true} : result;
      for (const [id, size] of plan.sizes) propertyAppliedSizes.set(id, size);
    }
    if (!current()) return {ok: false, stale: true};
    propertyBaseSizes = plan.baseSizes;
    propertyGeometryRevisions = plan.geometryRevisions;
    return publishPropertyScene(null, config, data.lines, data, current);
  };
  const schedulePropertiesRefresh = scene => {
    if (!propertiesConfig || !scene) return;
    const config = propertiesConfig;
    const token = ++propertiesToken;
    const expected = session.snapshot;
    const mine = generation;
    propertyContent(config, scene, token, expected).then(data => {
      if (!data.ok || token !== propertiesToken || mine !== generation) return;
      return enqueue(async current => {
        if (!current() || token !== propertiesToken || mine !== generation
          || session.snapshot?.revision !== expected?.revision
          || (session.snapshot?.layoutVersion ?? 0) !== (expected?.layoutVersion ?? 0)) return {ok: false, stale: true};
        const stillCurrent = () => current() && token === propertiesToken && mine === generation;
        const applied = await applyProperties(config, data, stillCurrent);
        if (!applied.ok && !applied.stale && !applied.cancelled) publish({error: applied.error ?? 'The property change was refused.'});
        return applied;
      });
    }).catch(() => {});
  };
  let hoverTimer;
  let fullToken = 0;
  const MAX_LINE_EDGES = 8;

  // `state.hide` in one form: keys sorted, lists sorted (the engine and the host may spell the same hide in another order).
  const canonicalHide = hide => Object.fromEntries(Object.keys(hide).sort().map(k =>
    [k, Array.isArray(hide[k]) ? [...hide[k]].sort() : hide[k]]));

  // After an applied change: the new scene, its difference to the one before, the highlight and the details asked again.
  const settle = async (extra = {}, current = () => true) => {
    const rawScene = scenes ? await session.scene() : null;
    // Drop old formatted values on every view/content publication. A filtered read below reattaches only values for the
    // current visible nodes and content revision, so a patch or import can never briefly show another revision's data.
    if (propertiesConfig) propertyLines = new Map();
    const scene = propertiesConfig?.mode === 'inside' || propertiesConfig?.mode === 'grow'
      ? propertiesScene(rawScene, propertyLines, propertiesConfig.mode) : rawScene;
    const highlight = await refreshHighlight(state.highlight);
    const details = await detailsOf(state.selection, scene);
    if (!current()) return;
    publish({
      details, selection: details ? state.selection : null,
      snapshot: session.snapshot, scene, diff: scenes ? sceneDiff(state.scene, scene) : null, highlight, error: null,
      hoverPath: state.hover && pathOf && scene ? pathOf(scene, state.hover) : null, fullPath: null,
      canBack: back.length > 0, backDepth: back.length, canForward: forward.length > 0,
      backLabel: back.at(-1)?.label ?? null, forwardLabel: forward.at(-1)?.label ?? null, steps: state.steps + 1, ...extra,
      ...(extra.hide && {hide: canonicalHide(extra.hide)}),
    });
    resume(details);
    prefetchScene(scene);
    schedulePropertiesRefresh(rawScene);
  };

  // The refinement under way on the second engine: its job, the state it started from, the last publication applied.
  let job = null;
  let jobs = 0;
  // Ends the refinement under way (its later results are dropped); `reason` is reported in `state.refined`.
  const stopRefinement = reason => {
    if (!job) return;
    const stopped = job;
    job = null;
    clearTimeout(stopped.timer);
    stopped.abort.abort();
    publish({refining: null, refined: {op: stopped.op, applied: stopped.applied > 0, [reason]: true}});
  };
  // Whether a refinement result still fits the view: the view is the one the job started from (or the job's own last
  // publication), and the result is the next layout of it.
  const fits = (j, snapshot) => {
    const now = session.snapshot;
    const shown = j.base.layoutVersion + (j.applied > 0 ? 1 : 0);
    return !!now && !!snapshot && now.revision === j.base.revision && (now.layoutVersion ?? 0) === shown
      && snapshot.revision === j.base.revision && snapshot.baseRevision === j.base.revision
      && (snapshot.layoutVersion ?? 0) === j.base.layoutVersion + 1;
  };
  // Applies a refinement result after the steps queued before it; a result the view has moved away from is discarded
  // and counted.
  const applyRefined = (j, snapshot, final) => enqueue(async current => {
    if (job !== j) return {ok: false, stale: true};
    if (!fits(j, snapshot)) {
      if (final) job = null;
      publish({discarded: state.discarded + 1, ...(final ? {refining: null, refined: {op: j.op, applied: false, stale: true}} : {})});
      return {ok: false, stale: true};
    }
    const loaded = await session.load(snapshot);
    if (!current()) return {ok: false, cancelled: true};
    if (!loaded.ok) {
      publish({error: loaded.error ?? 'The refined layout was refused.'});
      return loaded;
    }
    j.applied += 1;
    if (final) job = null;
    j.onApplied?.(snapshot, {final, shown: j.applied});
    await settle(final
      ? {refining: null, refined: {op: j.op, applied: true, optimization: snapshot.optimization ?? null}}
      : {refining: {op: j.op, jobId: j.id, shown: j.applied}}, current);
    return {ok: true, applied: true};
  });

  // A change the user makes: its decisions before and after are remembered (unless `remember` is false), so that `back`
  // undoes it. A refinement under way is stopped: its result would be for the view before the change.
  // `settles`: the change moves nodes and alters no decision.
  const change = (label, run, extra = () => ({}), remember = true, merge = false, settles = false) => enqueue(async current => {
    if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
    stopRefinement('cancelled');
    const before = remember ? await intent() : null;
    if (!settles) await beforeChange(before);
    const beforeMark = remember ? await mark() : null;
    const result = await run();
    if (!current()) return {ok: false, cancelled: true};
    if (!result.ok) {
      publish({error: result.error ?? 'The engine refused the change.'});
      return result;
    }
    const after = remember ? await intent() : null;
    const afterMark = remember ? await mark() : null;
    if (!current()) return {ok: false, cancelled: true};
    // A look into a container belongs to the view before the change.
    if (state.peek) state = Object.freeze({...state, peek: null});
    if (remember && merge && back.length) {
      // A follow-up of the last change (such as a container keeping the size a drop gave it): one entry for both.
      const last = back.at(-1);
      last.after = after;
      last.afterMark = afterMark;
      if (same(last.before, last.after)) back.pop();
      forward = [];
    } else if (remember && !same(before, after)) {
      back.push({label, before, after, beforeMark, afterMark});
      if (back.length > historyLimit) back.shift();
      forward = [];
    }
    await settle(extra(), current);
    return result;
  });

  // Back and forward: the kept snapshot of that side comes back with its geometry (#148); when it is no longer kept or the
  // graph changed since, the engine restores the remembered decisions and lays the view out again. A refused step keeps
  // the entry.
  const step = direction => enqueue(async current => {
    stopRefinement('cancelled');
    const from = direction < 0 ? back : forward;
    const entry = from.at(-1);
    if (!entry) return {ok: false, error: direction < 0 ? 'Nothing to undo.' : 'Nothing to redo.'};
    const kept = direction < 0 ? entry.beforeMark : entry.afterMark;
    let result = kept == null ? null : await session.recall(kept);
    if (result && !result.ok && !result.evicted && !result.changed) {
      publish({error: result.error ?? 'The engine refused the step.'});
      return result;
    }
    if (result?.ok) {
      result = {...result, relaidOut: false};
    } else {
      result = await session.apply({op: 'restore', intent: direction < 0 ? entry.before : entry.after});
      if (result.ok) result = {...result, relaidOut: true};
    }
    if (!current()) return {ok: false, cancelled: true};
    if (!result.ok) {
      publish({error: result.error ?? 'The engine refused the restore.'});
      return result;
    }
    from.pop();
    (direction < 0 ? forward : back).push(entry);
    if (state.peek) state = Object.freeze({...state, peek: null});
    const hidden = (direction < 0 ? entry.before : entry.after).hidden ?? {};
    await settle({hide: hidden}, current);
    return result;
  });

  const controller = {
    /** The current state (a new frozen object after every change; the same object while nothing changed). */
    getState: () => state,

    /** Calls `listener` after every change of the state; returns the function that stops it. */
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },

    /** Lays out `graph` and starts the view on it (see `session.import`); the history and the highlight start empty. */
    import(graph, init) {
      stopRefinement('cancelled');
      back = [];
      forward = [];
      return enqueue(async current => {
        const result = await session.import(graph, init);
        if (!current()) return {ok: false, cancelled: true};
        if (!result.ok) {
          publish({error: result.error ?? 'The import failed.'});
          return result;
        }
        newView();
        state = Object.freeze({...state, scene: null, highlight: null, selection: null, details: null, hover: null, hoverPath: null, fullPath: null,
          search: null, focus: null, peek: null, hide: {}, steps: 0});
        await settle({}, current);
        return result;
      }, {fresh: true});
    },

    /** Opens container `id` (nothing when it is open). */
    open(id) { return change(`Open ${id}`, () => session.expand(id)); },
    /** Closes container `id` (nothing when it is closed). */
    close(id) { return change(`Close ${id}`, () => session.collapse(id)); },
    /** Opens or closes container `id`. */
    toggle(id) { return change(`Toggle ${id}`, () => session.toggle(id)); },
    /**
     * Provisional (#825): opens every container of the view; with `depth` d the containers at levels 0 to d-1 (0 is the top level),
     * those below stay as they are: one request, one layout, one step for `back`.
     */
    expandAll({depth} = {}) {
      return change('Expand all', () => session.toggleContainers(depth === undefined ? 'all' : {below: depth}, 'expanded'));
    },
    /** Provisional (#825): closes every container of the view: one request, one layout, one step for `back`. */
    collapseAll() { return change('Collapse all', () => session.toggleContainers('all', 'collapsed')); },

    /**
     * Shows the next `count` (default `page`) children of `container`'s `+N more` box; on the last page the container is
     * whole again. A collapsed container opens in part with its first page. `container` may also be the rest's id
     * (`rest:<container>`).
     */
    showRest(container, count = page) {
      const id = container.startsWith('rest:') ? container.slice(5) : container;
      return change(`Next ${count} of ${id}`, () => session.apply({op: 'reveal', more: {container: id, count}}));
    },

    /** Opens the groups that hold `nodeIds` (only as far as needed with `partial`, the default). */
    reveal(nodeIds, init) { return change('Reveal', () => session.reveal(nodeIds, init)); },

    /** Opens every direct child of one visible aggregation, retaining the nested groups' decisions. */
    showAll(id, init) {
      return change(`Show all of ${id}`, async () => {
        const scene = state.scene ?? await session.scene();
        const request = showAllRequest(scene, id, init);
        return request ? session.apply(request) : {ok: true, unchanged: true};
      });
    },

    /** Provisional (#338): show selected properties on visible leaves; null hides them and restores owned geometry. */
    showProperties(options) {
      let config;
      try { config = options === null ? null : normalizeProperties(options); }
      catch (error) { return Promise.resolve({ok: false, error: error.message}); }
      const previous = propertiesConfig;
      const token = ++propertiesToken, mine = generation;
      propertiesConfig = config;
      const current = () => token === propertiesToken && mine === generation;
      if (!config) return enqueue(async alive => {
        const valid = () => alive() && current();
        if (!valid()) return {ok: false, cancelled: true};
        if (appliedPropertyMode() !== 'inside') {
          const restored = await restorePropertyGeometry(valid);
          if (!restored.ok) { if (valid()) propertiesConfig = previous; return restored; }
        }
        const result = await publishPropertyScene(null, null, new Map(), {}, valid);
        if (result.ok) { propertiesBase = null; propertyBaseSizes.clear(); }
        return result;
      });
      // Capture the current view in queue order, then load outside the queue so edits and switching off never wait on IO.
      return enqueue(async alive => {
        if (!alive() || !current()) return {ok: false, cancelled: true};
        if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
        const scene = state.scene ?? await session.scene();
        return {ok: true, scene, expected: session.snapshot};
      }).then(async prepared => {
        if (!prepared.ok) return prepared;
        try {
          const data = await propertyContent(config, prepared.scene, token, prepared.expected);
          if (!current()) return {ok: false, stale: true};
          if (!data.ok) {
            propertiesConfig = previous;
            if (!data.stale) publish({error: data.error ?? 'The properties could not be loaded.'});
            return data;
          }
          return enqueue(async alive => {
            const valid = () => alive() && current();
            if (!valid() || session.snapshot?.revision !== prepared.expected?.revision
              || (session.snapshot?.layoutVersion ?? 0) !== (prepared.expected?.layoutVersion ?? 0)) return {ok: false, stale: true};
            if (config.mode !== 'inside' || appliedPropertyMode() !== 'inside') stopRefinement('cancelled');
            let result;
            try { result = await applyProperties(config, data, valid); }
            catch (error) { result = {ok: false, error: error.message ?? String(error)}; }
            if (!result.ok && valid()) {
              propertiesConfig = previous;
              publish({error: result.error ?? 'The property change was refused.'});
            }
            return result;
          });
        } catch (error) {
          if (!current()) return {ok: false, stale: true};
          propertiesConfig = previous;
          publish({error: error.message ?? String(error)});
          return {ok: false, error: error.message ?? String(error)};
        }
      });
    },

    /** Hides nodes by kind or id and edges by kind (see `session.filter`); `{}` shows everything again. */
    filter(hide = {}) { return change('Filter', () => session.filter(hide), () => ({hide})); },

    /** Highlights the paths from `from` to `to` (see `session.trace`) until it is cleared; the view does not change. */
    trace(from, to, init) {
      return enqueue(async () => {
        const answer = await session.trace(from, to, init);
        if (!answer.ok) {
          publish({error: answer.error ?? 'No path.'});
          return answer;
        }
        publish({highlight: {kind: 'trace', from, to, init, answer}, error: null});
        return answer;
      });
    },

    /** Highlights the neighbourhood of `nodeId` (one id or a list; see `session.neighbourhood`) until it is cleared. */
    neighbourhood(nodeId, init) {
      return enqueue(async () => {
        const answer = await session.neighbourhood(nodeId, init);
        if (!answer.ok) {
          publish({error: answer.error ?? 'No neighbourhood.'});
          return answer;
        }
        publish({highlight: {kind: 'neighbourhood', nodeId, init, answer}, error: null});
        return answer;
      });
    },

    /** Opens what the highlight passes through (the groups on a path or around a neighbourhood). */
    revealHighlight() {
      const nodes = state.highlight?.answer?.nodes;
      return nodes?.length ? controller.reveal(nodes) : Promise.resolve({ok: true, unchanged: true});
    },

    /** Clears the highlight. */
    clearHighlight() { if (state.highlight) publish({highlight: null}); },

    /**
     * Selects a node (`{nodeId}`) or an edge (`{edgeId}`: a drawn line or an edge of the source graph), or nothing
     * (`null`): `state.details` then holds what the engine knows about it (see `session.details`), asked again after
     * every change until the selection is cleared. How it is shown (a panel, a tooltip, a zoom to `details.node.bounds`)
     * is the host's; domain attributes the host looks up by id. Not a step for `back`.
     */
    select(target) {
      const selection = target ? ('nodeId' in target ? {nodeId: target.nodeId} : {edgeId: target.edgeId}) : null;
      if (!selection) {
        if (state.selection || state.details) publish({selection: null, details: null});
        return Promise.resolve({ok: true});
      }
      detailsToken += 1;
      const result = enqueue(async current => {
        const answer = await askDetails(selection);
        if (!current()) return {ok: false, cancelled: true};
        if (!answer.ok) {
          if (!answer.demand || typeof resolveDemand !== 'function') {
            publish({error: answer.error ?? 'No details.'});
            return answer;
          }
          const structural = await structuralOf(selection);
          if (!current()) return {ok: false, cancelled: true};
          // Provisional (#336): the structure at once; the properties follow (`state.details.properties`, `whenLoaded()`).
          publish({selection, details: structural, error: null});
          loadDetails(selection, answer.demand);
          return structural;
        }
        publish({selection, details: answer, error: null});
        return answer;
      });
      return result;
    },

    /**
     * Provisional (#336): resolves when the properties of the selection are published (the details, or `{ok: false,
     * cancelled: true}` when the selection or the view changed first); at once when none are loading.
     */
    whenLoaded() { return loading; },

    /**
     * Finds nodes by label or id (see `session.find`), also those the view hides; the answer is also `state.search`
     * until `clearSearch`. Read only.
     */
    find(query, init) {
      return enqueue(async current => {
        const answer = await session.find(query, init);
        if (!current()) return {ok: false, cancelled: true};
        if (!answer.ok) {
          publish({error: answer.error ?? 'Nothing found.'});
          return answer;
        }
        publish({search: {query, answer}, error: null});
        return answer;
      });
    },

    /**
     * A look into the collapsed container `nodeId` without opening it (see `session.peek`): `state.peek` holds its contents
     * as a small scene until `closePeek` or the next change. Read only, not a step for `back`.
     */
    peek(nodeId, init) {
      return enqueue(async current => {
        const answer = await session.peek(nodeId, init);
        if (!current()) return {ok: false, cancelled: true};
        if (!answer.ok) {
          publish({error: answer.error ?? 'Nothing to look into.'});
          return answer;
        }
        publish({peek: {nodeId, answer}, error: null});
        return answer;
      });
    },

    /**
     * Provisional (ADR 0023, R1): changes the session's content (see `session.payload`) and asks the selection's details
     * again, so that `state.details` shows the new properties. Not a step for `back`: content is not a view decision.
     */
    payload(change) {
      return enqueue(async current => {
        detailsToken += 1;
        prefetched.clear();
        const answer = await session.payload(change);
        if (!current()) return {ok: false, cancelled: true};
        if (!answer.ok) {
          publish({error: answer.error ?? 'The content was refused.'});
          return answer;
        }
        const details = await detailsOf(state.selection);
        if (!current()) return {ok: false, cancelled: true};
        publish({details, contentRevision: answer.contentRevision, error: null});
        resume(details);
        if (propertiesConfig) {
          const scene = await session.scene();
          if (!current()) return {ok: false, cancelled: true};
          propertyLines = new Map();
          publish({scene});
          schedulePropertiesRefresh(scene);
        }
        return answer;
      });
    },

    /** Ends the look into a container. */
    closePeek() { if (state.peek) publish({peek: null}); },

    /** Clears the search. */
    clearSearch() { if (state.search) publish({search: null}); },

    /**
     * Brings node `nodeId` into view: opens the groups that hide it (a step for `back`; not with `reveal: false`, and only
     * as far as needed unless `partial: false`), selects it (`state.details`), and sets `state.focus` to
     * `{nodeId, bounds, serial}`: the bounds of the box that shows it, for the host's camera to center or fit (`serial`
     * counts focus requests, so the same node can be focused again). `bounds` is null when the view hides it anyway (a
     * filter).
     */
    async focus(nodeId, {reveal = true, partial} = {}) {
      let answer = await controller.select({nodeId});
      if (!answer.ok) return answer;
      if (reveal && answer.node.shownAs !== nodeId) {
        const shown = await change(`Show ${nodeId}`,
          () => session.reveal([nodeId], partial === undefined ? undefined : {partial}));
        if (!shown.ok) return shown;
        answer = state.details ?? answer;
      }
      const node = answer.node;
      publish({focus: {nodeId, bounds: node.bounds ?? null, shownAs: node.shownAs ?? null, serial: (state.focus?.serial ?? 0) + 1}});
      return {ok: true, focus: state.focus};
    },

    /**
     * Keyboard navigation: moves the selection from the selected node (or, without one, to the first top-level node)
     * the way `direction` says (see `navigateScene`) and sets `state.focus` for the camera, without opening anything
     * (not a step for `back`). `{ok: false, none: true}` when nothing lies that way; a closed container has no child to go
     * to until it is opened.
     */
    async navigate(direction) {
      const step = await enqueue(async current => {
        const scene = state.scene ?? await session.scene();
        if (!current()) return {ok: false, cancelled: true};
        if (!scene) return {ok: false, error: 'Nothing imported yet.'};
        const from = state.selection?.nodeId ?? null;
        const nodeId = navigateScene(scene, from, direction);
        if (!nodeId) {
          const node = scene.nodes.find(n => n.id === from);
          return {ok: false, none: true, ...(direction === 'child' && node?.collapsed ? {collapsed: true} : {})};
        }
        return {ok: true, nodeId};
      });
      if (!step.ok) return step;
      const focused = await controller.focus(step.nodeId, {reveal: false});
      return focused.ok ? {ok: true, nodeId: step.nodeId, focus: focused.focus} : focused;
    },

    /**
     * Refines the current view on the second engine (option `refine`): `{op: 'refine'}` by default, or
     * `refineProgressive` (intermediate results shown as they arrive, at most one per `publicationInterval`),
     * `structuredRefine`, with any further fields of the request (such as `threads`). It starts after the steps queued
     * before it and runs beside the interactive ones; `state.refining` names it meanwhile. A result is applied only if
     * the view is still the one it started from (otherwise `state.refined.stale` and `state.discarded` counts it); a
     * change, a step back or a new refinement stops it (`cancelled`). Not a step for `back`: it changes the layout, not a
     * decision. `onApplied(snapshot, {final, shown})` is called for every result applied (for a host that draws from the
     * snapshot itself).
     */
    refine(request = {}, {onApplied} = {}) {
      if (!refineRun) return Promise.resolve({ok: false, error: 'No refinement engine (option refine).'});
      const op = request.op ?? 'refine';
      return enqueue(async () => {
        if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
        stopRefinement('cancelled');
        const snapshot = session.snapshot;
        const j = {id: `refine-${++jobs}`, op, base: {revision: snapshot.revision, layoutVersion: snapshot.layoutVersion ?? 0},
          applied: 0, lastSequence: 0, pending: null, timer: null, abort: new AbortController(), onApplied};
        job = j;
        publish({refining: {op, jobId: j.id, shown: 0}});
        return {ok: true, j, snapshot};
      }).then(started => {
        if (!started.ok) return started;
        const {j, snapshot} = started;
        // Intermediate results: the first at once, then the newest one per interval.
        const showPending = () => {
          j.timer = null;
          const next = j.pending;
          j.pending = null;
          if (next && job === j) {
            applyRefined(j, next, false);
            j.timer = setTimeout(showPending, publicationInterval);
          }
        };
        const onPublication = publication => {
          if (job !== j || publication?.jobId !== j.id || !(publication.sequence > j.lastSequence)) return;
          j.lastSequence = publication.sequence;
          j.pending = publication.snapshot;
          if (j.timer === null) showPending();
        };
        return Promise.resolve(refineRun({...request, op, jobId: j.id, snapshot, expectedRevision: j.base.revision,
          expectedLayoutVersion: j.base.layoutVersion}, {onPublication, signal: j.abort.signal}))
          .then(answer => {
            if (job !== j) return {ok: false, cancelled: true};
            clearTimeout(j.timer);
            j.timer = null;
            if (!answer?.ok) {
              job = null;
              publish({refining: null, refined: {op, applied: j.applied > 0, error: answer?.error ?? 'The refinement failed.'}});
              return {ok: false, error: answer?.error};
            }
            return applyRefined(j, answer.snapshot, true).then(r => ({...r, answer}));
          }, error => {
            if (job !== j) return {ok: false, cancelled: true};
            job = null;
            publish({refining: null, refined: {op, applied: j.applied > 0, error: error.message ?? String(error)}});
            return {ok: false, error: error.message ?? String(error)};
          });
      });
    },

    /** Stops the refinement under way (`state.refined.cancelled`); its later results are dropped. */
    cancelRefinement() { stopRefinement('cancelled'); },

    /**
     * The view as a value to keep or share: the decisions (the engine's intent: open groups, pages, filter, options), the
     * highlight and the selection, and the digest of the graph it belongs to. `encodeBookmark` makes it text for a URL;
     * `compactBookmark` gives a much shorter one.
     */
    bookmark() {
      return enqueue(async () => {
        if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
        return {ok: true, bookmark: {version: 1, digest: await digest(), intent: await intent(), ...marks()}};
      });
    },

    /**
     * Provisional: the view as a short text for a URL, `{ok, text}` (`b1.…`, base64url), made by the engine (operation
     * `compactBookmark`): only what differs from the view as it was imported, every id once, with the highlight and the
     * selection. `openBookmark(text)` opens it.
     */
    compactBookmark() {
      return enqueue(async () => {
        if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
        await readDefaults();
        const answer = await session.apply(withDefaults({op: 'compactBookmark', ...marks()}));
        if (!answer.ok) publish({error: answer.error ?? 'No bookmark.'});
        return answer;
      });
    },

    /**
     * Opens a bookmark on the current graph (a step for `back`): its decisions, highlight and selection. `bookmark` is the
     * value of `bookmark()` or a text (of `compactBookmark` or `encodeBookmark`). A bookmark in the long form of another
     * graph is refused unless `force`: one with another digest that the engine does not find to be this graph with the
     * bookmark's own shapes, directions, strategies, routing and ports (`readBookmark`, `sameSource`). A compact one, and
     * a forced one of another graph, is read against the graph (`readBookmark`): what names an id the graph no longer has
     * is left out, and the result says so (`missing`, `ignored`, `sameSource`, `sameDefaults`).
     */
    openBookmark(bookmark, {force = false} = {}) {
      return enqueue(async current => {
        if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
        const compact = typeof bookmark === 'string' && compactText.test(bookmark);
        let opened = bookmark;
        if (typeof bookmark === 'string' && !compact) {
          try { opened = decodeBookmark(bookmark); } catch { opened = null; }
        }
        if (!compact && (opened?.version !== 1 || typeof opened.intent !== 'object')) {
          return {ok: false, error: 'Not a view bookmark.'};
        }
        const now = !compact && opened.digest ? await digest() : null;
        let other = false;
        let read = null;
        if (now && opened.digest !== now) {
          // The digest is of the graph with the shapes, directions and so on of the bookmarked view: the engine says
          // whether this is that graph.
          read = await session.apply({op: 'readBookmark', bookmark: opened});
          if (!current()) return {ok: false, cancelled: true};
          other = !(read.ok && read.sameSource);
        }
        if (other && !force) {
          const error = 'The bookmark belongs to another graph.';
          publish({error});
          return {ok: false, error};
        }
        stopRefinement('cancelled');
        const before = await intent();
        await readDefaults(before);
        let report = {};
        if (compact || other) {
          if (compact) read = await session.apply(withDefaults({op: 'readBookmark', text: bookmark}));
          if (!current()) return {ok: false, cancelled: true};
          if (!read.ok) {
            publish({error: read.error ?? 'The engine refused the bookmark.'});
            return read;
          }
          const {sameSource, sameDefaults, missing, ignored} = read;
          report = {sameSource, sameDefaults, missing, ignored};
          opened = read.bookmark;
        }
        const beforeMark = await mark();
        const result = await session.apply({op: 'restore', intent: opened.intent});
        if (!current()) return {ok: false, cancelled: true};
        if (!result.ok) {
          publish({error: result.error ?? 'The engine refused the bookmark.'});
          return {...result, ...report};
        }
        const after = await intent();
        if (!same(before, after)) {
          back.push({label: 'Open bookmark', before, after, beforeMark, afterMark: await mark()});
          if (back.length > historyLimit) back.shift();
          forward = [];
        }
        state = Object.freeze({...state, highlight: opened.highlight ?? null, selection: opened.selection ?? null});
        await settle({hide: opened.intent.hidden ?? {}}, current);
        return {...result, ...report};
      });
    },

    /**
     * What the pointer is over (`{nodeId}`, `{edgeId}` or `null`), for a renderer's hover state (a tooltip from the
     * scene's label, a lighter outline); no engine call. A tooltip with the engine's facts asks `select` or
     * `session.details` itself. `scene` (default the state's) is what the option `hoverPath` reads, for a host that draws a
     * scene the controller does not hold (`scenes: false`).
     */
    hover(target, scene = state.scene) {
      const next = target ? ('nodeId' in target ? {nodeId: target.nodeId} : {edgeId: target.edgeId}) : null;
      if (same(next, state.hover)) return;
      // Provisional (#984, stage 1): the path through the element, from the scene (the host's `hoverPath`), no engine call.
      publish({hover: next, hoverPath: next && pathOf && scene ? pathOf(scene, next) : null});
      // Provisional (#336): the element under the pointer is loaded ahead (debounced), so that its details open at once.
      clearTimeout(hoverTimer);
      if (next && typeof resolveDemand === 'function') {
        hoverTimer = setTimeout(() => {
          if (!same(next, state.hover)) return;
          // Only what the scene draws (a line or box of the view may stand for several elements; its own id is asked).
          if (next.nodeId !== undefined ? state.scene?.nodes.some(n => n.id === next.nodeId) : state.scene?.routes.some(r => r.id === next.edgeId)) {
            prefetch(next.nodeId !== undefined ? {nodeIds: [next.nodeId]} : {edgeIds: [next.edgeId]});
          }
        }, prefetchDelay);
        hoverTimer.unref?.();
      }
    },

    /**
     * Provisional (#984, stage 2): the full path through a node or a route from the engine (`neighbourhood` before and
     * after it, `depth` hops, default 4), beyond what the scene shows: edges folded into collapsed boxes, the hidden part
     * of a partial graph. Read only; `state.fullPath` is `{target, depth, nodes, edges, visible: {nodes, routes},
     * distance}` (the node ids of the source graph with their hops; `visible` is what the view shows of them). A step or
     * another request that came in meanwhile discards the answer (`{ok: false, cancelled: true}`); a new scene clears
     * it. For a route the ends are the scene's `source` and `target` (`scene`: default the state's); a box's own id is asked as it is.
     */
    async hoverFull(target, {depth = 4, edgeKinds, maxSteps, overBudget, scene = state.scene} = {}) {
      if (!target) { controller.clearFullPath(); return {ok: true, cleared: true}; }
      const token = ++fullToken, mine = generation, snapshot = session.snapshot, revision = snapshot?.revision;
      const route = 'edgeId' in target ? scene?.routes.find(r => r.id === target.edgeId) : null;
      if ('edgeId' in target && !route) return {ok: false, error: `No route ${target.edgeId} in the scene.`};
      let moreEdges = 0;
      let before = 'nodeId' in target ? target.nodeId : route.source, after = 'nodeId' in target ? target.nodeId : route.target;
      if (route) {
        // A line may stand for several edges of the source graph (a bundle, or edges folded into a collapsed box): the ends of
        // the first MAX_LINE_EDGES of them are where the path starts, so a held hover sends a bounded number of requests
        // (1 + MAX_LINE_EDGES + 2); `moreEdges` counts the others. Without an answer the line's own ends are used.
        const line = await session.details({edgeId: route.id, limit: MAX_LINE_EDGES});
        const listed = line.ok && line.route ? line.route.edges.slice(0, MAX_LINE_EDGES) : [];
        if (line.ok && line.route && line.route.edgeCount > listed.length) moreEdges = line.route.edgeCount - listed.length;
        const own = await Promise.all(listed.map(id => session.details({edgeId: id})));
        const ends = own.filter(d => d.ok && d.edge).map(d => d.edge);
        if (ends.length) { before = [...new Set(ends.map(e => e.source))]; after = [...new Set(ends.map(e => e.target).filter(Boolean))]; }
      }
      const init = {hops: depth, edgeKinds, maxSteps, overBudget};
      const [up, down] = await Promise.all([session.neighbourhood(before, {...init, direction: 'in'}), session.neighbourhood(after, {...init, direction: 'out'})]);
      if (token !== fullToken || mine !== generation || session.snapshot !== snapshot || session.snapshot?.revision !== revision) return {ok: false, cancelled: true};
      for (const answer of [up, down]) if (!answer.ok) { publish({error: answer.error ?? 'No path.'}); return answer; }
      const union = (a, b) => [...new Set([...a, ...b])];
      const distance = {...up.distance};
      for (const [id, d] of Object.entries(down.distance ?? {})) distance[id] = Math.min(d, distance[id] ?? Infinity);
      const hops = {...up.hops};
      for (const [id, d] of Object.entries(down.hops ?? {})) hops[id] = Math.min(d, hops[id] ?? Infinity);
      const answer = {ok: true, target, depth, ...(moreEdges ? {moreEdges} : {}), nodes: union(up.nodes, down.nodes), edges: union(up.edges, down.edges), hops, distance,
        visible: {nodes: union(up.visible.nodes, down.visible.nodes), routes: union(up.visible.routes, down.visible.routes)}};
      publish({fullPath: answer, error: null});
      return answer;
    },

    /** Clears the full path of `hoverFull`. */
    clearFullPath() { fullToken += 1; if (state.fullPath) publish({fullPath: null}); },

    /**
     * Provisional (#336): loads the rows of nodes (`nodeIds`) and edges (`edgeIds`) through `resolveDemand` ahead of a
     * selection, once per revision. Resolves with `{ok, loaded}`; `{ok: false, unsupported: true}` without `resolveDemand`.
     */
    prefetch(ids) { return prefetch(ids ?? {}); },

    /** Undoes the last change (its decisions before it are restored). */
    back() { return step(-1); },
    /** Redoes the last undone change. */
    forward() { return step(1); },

    /**
     * Any other change of the engine's protocol (see `session.apply`), remembered for `back` under `label` (not with
     * `remember: false`, for steps that change no decision, such as settling).
     */
    apply(request, label = request.op, {remember = true, merge = false} = {}) {
      return change(label, () => session.apply(request), () => ({}), remember, merge, request.op === 'settle');
    },

    /**
     * Continues from `snapshot`, made by the host (a drag, a refinement, a loaded document); with `forget` the history and
     * the highlight start empty (another graph).
     */
    adopt(snapshot, {forget = false, remember = null} = {}) {
      return enqueue(async current => {
        // With `remember` (a label) the change from the session's snapshot to this one is remembered for `back`.
        stopRefinement('cancelled');
        const before = remember && session.snapshot ? await intent() : null;
        if (!forget && session.snapshot) await beforeChange(before);
        const beforeMark = before ? await mark() : null;
        const result = await session.load(snapshot, {reset: forget});
        if (!current()) return {ok: false, cancelled: true};
        if (!result.ok) {
          publish({error: result.error ?? 'The snapshot was refused.'});
          return result;
        }
        if (forget) {
          newView();
          back = [];
          forward = [];
          state = Object.freeze({...state, highlight: null, selection: null, details: null, hover: null, hoverPath: null, fullPath: null, search: null,
            focus: null, peek: null, hide: {}});
        } else if (before) {
          const after = await intent();
          if (!same(before, after)) {
            back.push({label: remember, before, after, beforeMark, afterMark: await mark()});
            if (back.length > historyLimit) back.shift();
            forward = [];
          }
        }
        await settle({hide: snapshot.options?.hidden ?? (forget ? {} : state.hide)}, current);
        return result;
      }, {fresh: forget});
    },

    /**
     * Provisional (#403): continues on the session's own current state, for a session that a host moved to a new revision under
     * the controller (`cache.view`: the controller's session is the cache entry's). Nothing is exported or loaded: the view is
     * only drawn again (the highlight, the selection's details and the scene are asked of the session as after any change). The
     * history stays; a step the controller started on the older revision answers stale at the engine, as after `adopt`. Where
     * the session was replaced or loaded anew, use `adopt(snapshot, {forget: true})`. `{ok: false}` without a snapshot yet.
     */
    resync() {
      return enqueue(async current => {
        stopRefinement('cancelled');
        if (!session.snapshot) return {ok: false, error: 'Nothing imported yet.'};
        await beforeChange(null);
        await settle({hide: state.hide}, current);
        if (!current()) return {ok: false, cancelled: true};
        return {ok: true, resynced: true, snapshot: session.snapshot};
      });
    },

    /**
     * Drops the steps queued and not started yet (they resolve `{ok: false, cancelled: true}`); a step under way finishes,
     * since an engine call cannot be stopped from outside.
     */
    cancel() { generation += 1; },
  };
  return controller;
}
