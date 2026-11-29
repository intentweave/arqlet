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

  // Per key: a generation that `invalidate` bumps, so that a fetch started before it can neither write the cache nor be applied.
  let allGen = 0;
  const keyGen = new Map(), missing = new Set();
  const stamp = key => `${allGen}.${keyGen.get(key) ?? 0}`;
  const forget = id => {
    if (id === undefined) { allGen++; cache.clear(); missing.clear(); pending.clear(); return; }
    const key = `${revision}|${id}`;
    keyGen.set(key, (keyGen.get(key) ?? 0) + 1);
    cache.delete(key); missing.delete(key); pending.delete(key);
  };

  /** A cluster's scene from the cache or the host; null when stale, missing or failed (asked once per revision). */
  async function scene(id) {
    const key = `${revision}|${id}`;
    if (cache.has(key)) return cache.get(key);
    if (missing.has(key)) return null;
    const asked = revision, generation = stamp(key);
    let promise = pending.get(key);
    if (!promise) {
      promise = (async () => options.sceneFor?.(id, {revision: asked}))();
      pending.set(key, promise);
    }
    let result, failed = false;
    try { result = await promise; } catch (error) { failed = true; if (generation === stamp(key)) options.onError?.(error, id); }
    if (pending.get(key) === promise) pending.delete(key);
    const sceneRevision = result ? options.sceneRevision?.(result) : undefined;
    if (isStale({requested: asked, current: revision, sceneRevision})) {
      options.onStale?.({clusterId: id, requested: asked, current: revision, sceneRevision});
      return null;
    }
    if (generation !== stamp(key)) {
      options.onStale?.({clusterId: id, requested: asked, current: revision, sceneRevision, reason: 'invalidated'});
      return null;
    }
    if (failed || !result) { missing.add(key); return null; }
    cache.set(key, result);
    return result;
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
    await tryEnter(pick.id, false);
  }

  const allowed = () => !destroyed && !!renderer && handOverOn && mayHandOver({enabled: enabled(), paused: userPaused, orbit: renderer.orbit, galaxy: renderer.galaxy, lens: renderer.lens});

  /** The one way into a scene view (the decision and `enter(id)`): asks for the scene, then applies it only if the world stood still. */
  async function tryEnter(id, explicit) {
    if (state !== 'overview' || entering || !allowed()) return false;
    const token = entering = {id}, shownRevision = revision, shownRenderer = renderer;
    const {width, height} = size();
    try {
      const sc = await scene(id);
      // The world may have moved on while the scene was fetched: a new revision or overview, a destroy, another hand-over,
      // or (for the decision) a view that no longer is covered. Then nothing is applied.
      if (entering !== token || state !== 'overview' || renderer !== shownRenderer || shownRevision !== revision || !sc || !allowed()) return false;
      const m = renderer.model, i = m.index.get(id);
      if (i === undefined) return false;
      if (!explicit && !enterDecision(m.overview, [{id, index: i}], renderer.view, width, height, thresholds)) return false;
      await enter(id, i, sc, renderer.view, m, token);
      return state === 'scene' || state === 'entering';
    } catch (error) { options.onError?.(error, id); return false; }
    finally { if (entering === token) entering = null; }
  }

  async function enter(id, i, sc, v, model, token) {
    const host = doc.createElement('div');
    if (options.scene?.hostId) host.id = options.scene.hostId;
    host.className = 'lw-zoom-scene';
    host.dataset.cluster = id;
    host.style.cssText = `position:absolute;inset:0;opacity:0;pointer-events:none;transition:opacity ${FADE_MS}ms linear;background:${options.scene?.hostBackground ?? 'rgb(12,16,24)'}`;
    if (options.pinch !== false) host.style.touchAction = 'none';
    if (options.keyboard !== false) host.tabIndex = 0;
    container.append(host);
    state = 'entering';
    const hadFocus = doc.activeElement === canvas;
    handed = {id, i, scene: sc, host, view: null, unbind: null, unpinch: options.pinch !== false ? pinchOn(host) : null, revision};
    // The overview draws the cluster as the scene view does, so the hand-over changes nothing but who draws.
    renderer.setStructured('scene');
    const {hostId, hostBackground, background = [0.047, 0.063, 0.094, 1], ...rest} = options.scene ?? {};
    const near = options.near ?? {};
    const first = toSceneView(model, i, sc, v);
    const backend = options.backend ?? await sceneBackend({doc});
    if (!handed || handed.host !== host) { host.remove(); return; }
    const view = await dep.openSceneView(host, sc, {
      ...rest, backend, view: first, background,
      ...(near.svg && typeof near.svg === 'object' ? {svg: near.svg} : {}),
      ...(near.layer ? {near: near.layer} : {}), ...(near.budget !== undefined ? {budget: near.budget} : {}),
      ...(near.minPixels !== undefined ? {minPixels: near.minPixels} : {}), ...(near.hysteresis !== undefined ? {hysteresis: near.hysteresis} : {}),
      onView: next => sceneMoved(next),
    });
    if (!handed || handed.host !== host) { view.destroy(); host.remove(); return; }
    handed.view = view;
    handed.unbind = dep.bindSceneNavigation(host, view);
    state = 'scene';
    host.style.pointerEvents = '';
    if (hadFocus) host.focus?.();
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

  /** The overview's view that matches the open scene view, or null while it is still opening (the overview's own view stays). */
  const matching = () => (renderer && handed?.view ? toOverviewView(renderer.model, handed.i, handed.scene, handed.view.view) : null);

  /** Hands back to the overview at `view` (the overview's own); null leaves the overview's view as it is. */
  function leave(view, reason = 'zoom-out') {
    if (!handed) return;
    const gone = handed;
    handed = null; state = 'overview'; covered = false;
    if (reason === 'api') blocked = gone.id;
    if (view && renderer) renderer.setView(view);
    renderer?.setStructured(look);
    // Drawn once, with the view and look above, and going on with what ran before the pause.
    syncPause();
    gone.unbind?.(); gone.unpinch?.();
    gone.host.style.opacity = '0';
    gone.host.style.pointerEvents = 'none';
    if (doc.activeElement === gone.host) canvas.focus?.();
    later(() => { gone.view?.destroy(); gone.host.remove(); }, REST_MS);
    options.onLeave?.(gone.id, {reason});
  }

  // Pinch and keys, for whichever view draws.
  const current = () => (handed?.view ? handed.view.view : renderer?.view);
  const apply = view => { if (handed?.view) handed.view.setView(view); else renderer?.setView(view); };
  const cleanups = [];
  if (options.keyboard !== false) {
    if (canvas.tabIndex < 0 && !canvas.hasAttribute?.('tabindex')) canvas.tabIndex = 0;
    // On the container, so that keys work while the scene view's host has the focus; only for the canvas and the host.
    const onKey = e => {
      if (userPaused || e.metaKey || e.ctrlKey || e.altKey || /INPUT|SELECT|TEXTAREA/.test(e.target?.tagName ?? '')) return;
      if (e.target !== canvas && !(handed?.host && (handed.host === e.target || handed.host.contains?.(e.target)))) return;
      const view = current();
      if (!view) return;
      const {width, height} = size();
      const next = keyView(view, e.key, width, height);
      if (next) { e.preventDefault(); apply(next); }
    };
    const keyTarget = container ?? canvas;
    keyTarget.addEventListener('keydown', onKey);
    cleanups.push(() => keyTarget.removeEventListener('keydown', onKey));
  }
  // Two-finger pinch on an element (the canvas, a scene view's host): only its own touches, nothing else is stopped.
  function pinchOn(el) {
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
        e.stopImmediatePropagation(); e.preventDefault();
        apply(pinchView(start.view, start.points, [...fingers.values()]));
      }
    };
    const up = e => { if (fingers.delete(e.pointerId) && fingers.size < 2) start = null; };
    el.addEventListener('pointerdown', down);
    el.addEventListener('pointermove', move);
    for (const t of ['pointerup', 'pointercancel']) el.addEventListener(t, up);
    return () => {
      el.removeEventListener('pointerdown', down);
      el.removeEventListener('pointermove', move);
      for (const t of ['pointerup', 'pointercancel']) el.removeEventListener(t, up);
    };
  }
  if (options.pinch !== false) {
    canvas.style.touchAction = 'none';
    cleanups.push(pinchOn(canvas));
  }

  function dropHandOver(reason) {
    entering = null; blocked = null;
    if (handed) { handed.unbind?.(); handed.unpinch?.(); handed.view?.destroy(); handed.host.remove(); const gone = handed; handed = null; if (reason) options.onLeave?.(gone.id, {reason}); }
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
      dropHandOver('replaced');
      if (next.revision !== undefined && next.revision !== revision) revision = next.revision;
      forget();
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
      revision = next; forget();
      if (handed) leave(matching(), 'stale');
    },
    /** Forgets the cached scene of one cluster (or all), for a scene that changed under the same revision. */
    invalidate(id) { forget(id); },
    /** Hands over to this cluster's scene view now, if it is drawn structured; false when it did not. */
    async enter(id) { return tryEnter(id, true); },
    /** Hands back to the overview now. */
    leave() { if (handed) leave(matching(), 'api'); },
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
      forget();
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
