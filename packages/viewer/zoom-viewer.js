// Provisional (issue #306, ADR 0025 O4): the cluster overview and the scene view of a cluster as one view. The component
// owns the overview renderer (`overview-gl.js`) on the host's canvas and, when a structured cluster's disc covers the
// view, opens the scene view of that cluster (`scene-view.js`: GPU from afar, SVG or the host's own layer up close)
// above it, exactly where the overview shows it, and hands back on zoom-out. The decisions are pure functions in
// `zoom-handover.js`. One navigation serves both: wheel, drag, pinch and keys act on whichever draws.
//
// The host supplies the scenes: `sceneFor(clusterId, {revision})` returns the scene (or a promise of it) for a cluster
// drawn structured (`candidates()` lists them). Scenes are cached per revision; a scene whose request belongs to an older
// revision, or that `sceneRevision(scene)` places in another revision, is discarded and reported (`onStale`), never applied.
//
// No DOM beyond the canvas (and its parent, the container) passed in; a host in a worker draws the overview itself and
// uses `zoom-handover.js` for the decisions.
import {createOverviewRenderer, bindOverviewNavigation} from './overview-gl.js';
import {bindSceneNavigation, sceneBackend} from './scene-renderer.js';
import {openSceneView} from './scene-view.js';
import {coverage, thresholdsOf, mayHandOver, enterDecision, leaveDecision, drawersOf, isStale, toSceneView, toOverviewView, zoomAt, pinchView, keyView} from './zoom-handover.js';

const FADE_MS = 200, REST_MS = 220;

/**
 * options: `overview` (the model; or `setOverview` later), `overviewOptions` (`createOverviewRenderer`'s), `navigation`
 * (`bindOverviewNavigation`'s: onDoubleClick, onNodeDrag, draggable, lens, idle), `candidates()`, `sceneFor`, `revision`,
 * `enabled` (boolean or function), `thresholds`, `near` ({svg, budget, layer, ...}), `scene` (more options of
 * `openSceneView`, `background`, `hostBackground`, `hostId`), `backend`, `keyboard`, `pinch`, `deps` (replaceable renderers, for tests), and the events `onEnter`,
 * `onLeave`, `onSelect`, `onHover`, `onView`, `onStale`, `onError`.
 */
export function createZoomViewer(canvas, options = {}) {
  // Replaceable parts, for tests and hosts with their own renderers.
  const dep = {createOverviewRenderer, bindOverviewNavigation, openSceneView, bindSceneNavigation, ...options.deps};
  const container = options.container ?? canvas.parentElement;
  const doc = canvas.ownerDocument;
  let revision = options.revision ?? 0;
  let renderer = null, unbind = null, navigation = options.navigation ?? {}, rendererOptions = options.overviewOptions ?? {}, handOverOn = true, interactive = true;
  let state = 'overview', handed = null, entering = null, blocked = null, look = options.overviewOptions?.structured ?? 'cluster';
  let userPaused = false, covered = false, destroyed = false;
  const cache = new Map(), pending = new Map();
  const timers = new Set();
  const later = (fn, ms) => { const t = setTimeout(() => { timers.delete(t); fn(); }, ms); timers.add(t); };
  const thresholds = thresholdsOf(options.thresholds);
  const size = () => ({width: canvas.clientWidth, height: canvas.clientHeight});
  const idOf = index => (index >= 0 && renderer ? renderer.model.overview.ids[index] : null);
  const enabled = () => (typeof options.enabled === 'function' ? options.enabled() : options.enabled ?? true);
  
  function syncPause() {
    if (!renderer) return;
    const want = userPaused || covered;
    if (want && !renderer.paused) renderer.pause();
    else if (!want && renderer.paused) renderer.resume();
  }

  function bindNavigation() {
    unbind?.();
    unbind = renderer ? dep.bindOverviewNavigation(canvas, renderer, {
      ...navigation,
      ...(interactive ? {
        onClick: (index, e) => options.onSelect?.(idOf(index), index, e),
        onHover: (index, e) => options.onHover?.(idOf(index), index, e),
      } : {}),
    }) : null;
  }

  function makeRenderer(model) {
    const gpu = options.backend?.kind === 'webgpu' ? {device: options.backend.device} : {};
    renderer = dep.createOverviewRenderer(canvas, model, {
      ...gpu, ...rendererOptions,
      onView: view => { rendererOptions.onView?.(view); if (state !== 'scene') { options.onView?.(view, 'overview'); decide(); } },
    });
    bindNavigation();
  }

  /** A cluster's scene from the cache or the host; null when stale or unavailable. */
  async function scene(id) {
    const key = `${revision}|${id}`;
    if (cache.has(key)) return cache.get(key);
    const asked = revision;
    if (!pending.has(key)) pending.set(key, Promise.resolve(options.sceneFor?.(id, {revision: asked})));
    let result;
    try { result = await pending.get(key); } catch (error) { pending.delete(key); options.onError?.(error, id); return null; }
    pending.delete(key);
    if (isStale({requested: asked, current: revision, sceneRevision: result ? options.sceneRevision?.(result) : undefined})) {
      options.onStale?.({clusterId: id, requested: asked, current: revision, sceneRevision: result ? options.sceneRevision?.(result) : undefined});
      return null;
    }
    if (result) cache.set(key, result);
    return result ?? null;
  }

  /** Looks at the overview's view: hands over to a cluster's scene view when its disc covers the view. */
  async function decide() {
    if (state !== 'overview' || entering || !renderer || !handOverOn || destroyed) return;
    if (!mayHandOver({enabled: enabled(), paused: userPaused, orbit: renderer.orbit, galaxy: renderer.galaxy, lens: renderer.lens})) return;
    const model = renderer.model, {width, height} = size();
    let candidates = [...(options.candidates?.() ?? [])].map(id => ({id, index: model.index.get(id)}));
    // A cluster the host handed back by hand stays out until the view has left it (else the next view change enters again).
    if (blocked) {
      const b = candidates.find(c => c.id === blocked);
      if (!b || b.index === undefined || coverage(model.overview, b.index, renderer.view, width, height) < thresholds.leave) blocked = null;
      else candidates = candidates.filter(c => c.id !== blocked);
    }
    const pick = enterDecision(model.overview, candidates, renderer.view, width, height, thresholds);
    if (!pick) return;
    // The scenes are only asked for the cluster that covers the view, one at a time; the cache answers at once after that.
    const token = entering = {id: pick.id};
    const shownRevision = revision, shownRenderer = renderer;
    try {
      const sc = await scene(pick.id);
      // The world may have moved on while the scene was fetched: a new revision or overview, a destroy, or a view that
      // no longer is covered. Then nothing is applied.
      if (entering !== token || destroyed || renderer !== shownRenderer || shownRevision !== revision || !sc) return;
      const v = renderer.view, m = renderer.model;
      if (!mayHandOver({enabled: enabled(), paused: userPaused, orbit: renderer.orbit, galaxy: renderer.galaxy, lens: renderer.lens})) return;
      if (!enterDecision(m.overview, [{id: pick.id, index: m.index.get(pick.id)}], v, width, height, thresholds)) return;
      await enter(pick.id, m.index.get(pick.id), sc, v);
    } catch (error) { options.onError?.(error, pick.id); }
    finally { if (entering === token) entering = null; }
  }

  async function enter(id, i, sc, v) {
    const host = doc.createElement('div');
    if (options.scene?.hostId) host.id = options.scene.hostId;
    host.className = 'lw-zoom-scene';
    host.dataset.cluster = id;
    host.style.cssText = `position:absolute;inset:0;opacity:0;transition:opacity ${FADE_MS}ms linear;background:${options.scene?.hostBackground ?? 'rgb(12,16,24)'}`;
    container.append(host);
    state = 'entering';
    handed = {id, i, scene: sc, host, view: null, unbind: null, revision};
    // The overview draws the cluster as the scene view does, so the hand-over changes nothing but who draws.
    renderer.setStructured('scene');
    const {hostId, hostBackground, background = [0.047, 0.063, 0.094, 1], ...rest} = options.scene ?? {};
    const near = options.near ?? {};
    const backend = options.backend ?? await sceneBackend({doc});
    const view = await dep.openSceneView(host, sc, {
      ...rest, backend, view: toSceneView(renderer.model, i, sc, v), background,
      ...(near.svg && typeof near.svg === 'object' ? {svg: near.svg} : {}),
      ...(near.layer ? {near: near.layer} : {}), ...(near.budget !== undefined ? {budget: near.budget} : {}),
      ...(near.minPixels !== undefined ? {minPixels: near.minPixels} : {}), ...(near.hysteresis !== undefined ? {hysteresis: near.hysteresis} : {}),
      onView: next => sceneMoved(next),
    });
    if (!handed || handed.host !== host) { view.destroy(); host.remove(); return; }
    handed.view = view;
    handed.unbind = dep.bindSceneNavigation(host, view);
    state = 'scene';
    requestAnimationFrame(() => { host.style.opacity = '1'; });
    // Once the scene view covers it, the overview stops drawing (idle breathing included) until it takes back.
    later(() => { if (handed?.host === host) { covered = true; syncPause(); } }, REST_MS);
    options.onEnter?.(id, {backend: view.backend, sceneView: view});
  }

  function sceneMoved(next) {
    if (!handed?.view) return;
    const {width, height} = size();
    const {i, scene: sc} = handed;
    const back = leaveDecision(renderer.model, i, sc, next, width, height, thresholds);
    options.onView?.(toOverviewView(renderer.model, i, sc, next), 'scene');
    if (back) leave(back);
  }

  /** Hands back to the overview at `view` (the overview's own), or at the matching one if omitted. */
  function leave(view, reason = 'zoom-out') {
    if (!handed) return;
    const gone = handed;
    handed = null; state = 'overview'; covered = false;
    if (reason === 'api') blocked = gone.id;
    if (view && renderer) renderer.setView(view);
    renderer?.setStructured(look);
    // Drawn once, with the view and look above, and going on with what ran before the pause.
    syncPause();
    gone.unbind?.();
    gone.host.style.opacity = '0';
    later(() => { gone.view?.destroy(); gone.host.remove(); }, REST_MS);
    options.onLeave?.(gone.id, {reason});
  }

  // Pinch and keys, for whichever view draws.
  const current = () => (handed?.view ? handed.view.view : renderer?.view);
  const apply = view => { if (handed?.view) handed.view.setView(view); else renderer?.setView(view); };
  const cleanups = [];
  if (options.keyboard !== false) {
    if (canvas.tabIndex < 0 && !canvas.hasAttribute?.('tabindex')) canvas.tabIndex = 0;
    const onKey = e => {
      if (userPaused || e.metaKey || e.ctrlKey || e.altKey || /INPUT|SELECT|TEXTAREA/.test(e.target?.tagName ?? '')) return;
      const view = current();
      if (!view) return;
      const {width, height} = size();
      const next = keyView(view, e.key, width, height);
      if (next) { e.preventDefault(); apply(next); }
    };
    canvas.addEventListener('keydown', onKey);
    cleanups.push(() => canvas.removeEventListener('keydown', onKey));
  }
  if (options.pinch !== false && container) {
    const fingers = new Map();
    let start = null;
    const rel = e => { const r = canvas.getBoundingClientRect(); return {x: e.clientX - r.left - r.width / 2, y: e.clientY - r.top - r.height / 2}; };
    const down = e => {
      if (e.pointerType !== 'touch') return;
      fingers.set(e.pointerId, rel(e));
      if (fingers.size === 2) start = {points: [...fingers.values()], view: current()};
    };
    const move = e => {
      if (!fingers.has(e.pointerId)) return;
      fingers.set(e.pointerId, rel(e));
      if (start && fingers.size === 2 && start.view) {
        e.stopPropagation(); e.preventDefault();
        apply(pinchView(start.view, start.points, [...fingers.values()]));
      }
    };
    const up = e => { if (fingers.delete(e.pointerId) && fingers.size < 2) start = null; };
    container.addEventListener('pointerdown', down, true);
    container.addEventListener('pointermove', move, true);
    for (const t of ['pointerup', 'pointercancel']) container.addEventListener(t, up, true);
    cleanups.push(() => {
      container.removeEventListener('pointerdown', down, true);
      container.removeEventListener('pointermove', move, true);
      for (const t of ['pointerup', 'pointercancel']) container.removeEventListener(t, up, true);
    });
  }

  function dropHandOver() {
    entering = null; blocked = null;
    if (handed) { handed.unbind?.(); handed.view?.destroy(); handed.host.remove(); handed = null; }
    state = 'overview'; covered = false;
  }

  const api = {
    /** The overview renderer (null before `setOverview`): for morphs, state, picking. */
    get overview() { return renderer; },
    /** The scene view of the cluster handed over to, or null. */
    get sceneView() { return handed?.view ?? null; },
    /** 'overview', 'entering' or 'scene' (see `drawersOf`). */
    get state() { return state; },
    get drawers() { return drawersOf(state); },
    /** The cluster whose scene view covers the overview, or null. */
    get cluster() { return handed?.id ?? null; },
    get revision() { return revision; },
    get paused() { return userPaused; },
    /** The view of whichever renderer draws, in that renderer's own coordinates. */
    get view() { const v = current(); return v ? {...v} : null; },
    setView(view) { apply(view); },
    /**
     * A new overview model: the renderer is built again (a scene view open on the old one is dropped). `renderer` are
     * the overview renderer's options (replacing the earlier ones), `navigation` the navigation's, `handOver: false`
     * keeps this overview from handing over and `interactive: false` from selecting and hovering (a rough one). A new `revision` discards cached and pending scenes.
     */
    setOverview(model, next = {}) {
      dropHandOver();
      if (next.revision !== undefined && next.revision !== revision) { revision = next.revision; cache.clear(); }
      renderer?.destroy();
      if (next.renderer) { rendererOptions = next.renderer; look = rendererOptions.structured ?? 'cluster'; }
      if (next.navigation) navigation = next.navigation;
      handOverOn = next.handOver !== false;
      interactive = next.interactive !== false;
      makeRenderer(model);
      syncPause();
      return renderer;
    },
    /** How structured clusters are drawn in the overview ('cluster' or 'scene'); while a scene view covers it, 'scene' stays until it hands back. */
    setLook(mode) { look = mode; if (state === 'overview') renderer?.setStructured(mode); },
    /** Rebinds the overview's navigation with new handlers (`idle`, `lens`, …); the unspecified ones stay. */
    setNavigation(next) { navigation = {...navigation, ...next}; bindNavigation(); },
    /**
     * The overview's model changed under the same revision or a new one: with a new revision the cached scenes are
     * dropped, and a scene view open on an older one hands back at once (its scene is stale).
     */
    setRevision(next) {
      if (next === revision) return;
      revision = next; cache.clear();
      if (handed) leave(renderer ? toOverviewView(renderer.model, handed.i, handed.scene, handed.view?.view ?? renderer.view) : null, 'stale');
    },
    /** Forgets the cached scene of one cluster (or all), for a scene that changed under the same revision. */
    invalidate(id) { if (id === undefined) cache.clear(); else cache.delete(`${revision}|${id}`); },
    /** Hands over to this cluster's scene view now, if it is drawn structured; false when it did not. */
    async enter(id) {
      if (state !== 'overview' || !renderer) return false;
      const i = renderer.model.index.get(id), sc = i === undefined ? null : await scene(id);
      if (!sc || state !== 'overview') return false;
      await enter(id, i, sc, renderer.view);
      return state === 'scene' || state === 'entering';
    },
    /** Hands back to the overview now. */
    leave() { if (handed) { const h = handed; leave(renderer ? toOverviewView(renderer.model, h.i, h.scene, h.view?.view ?? renderer.view) : null, 'api'); } },
    /** Stops all drawing and the decisions (a hidden page); the scene view only draws on input. */
    pause() { userPaused = true; syncPause(); },
    resume() { userPaused = false; syncPause(); if (!userPaused) decide(); },
    resize() { renderer?.resize(); handed?.view?.resize(); },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      for (const t of timers) clearTimeout(t);
      timers.clear();
      dropHandOver();
      for (const c of cleanups) c();
      unbind?.(); unbind = null;
      renderer?.destroy(); renderer = null;
      cache.clear(); pending.clear();
    },
  };
  if (options.overview) api.setOverview(options.overview);
  return api;
}

/** The zoom viewer with the best backend this browser offers (WebGPU, WebGL 2, WebGL 1); `options.prefer: 'webgl2'` skips WebGPU. */
export async function openZoomViewer(canvas, options = {}) {
  const backend = options.backend ?? await sceneBackend({prefer: options.prefer, doc: canvas.ownerDocument}).catch(() => null);
  return createZoomViewer(canvas, {...options, ...(backend ? {backend} : {})});
}
