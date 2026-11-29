// Provisional (issue #306, ADR 0025 O4): the decisions of the hand-over between the cluster overview and the scene view
// of a cluster, as pure functions (no DOM, no renderer): how well a cluster's disc covers the view, when the scene view
// takes over and when it hands back (hysteresis), who draws, which scene a reply may still be applied to, and the views
// that map one renderer's picture to the other's. `createZoomViewer` (`zoom-viewer.js`) only wires them to renderers.
import {sceneViewOf, overviewViewOf} from './overview.js';

/** The thresholds of the hand-over: the disc covers the view at 1.05 and hands back below 0.95 (hysteresis of 0.1). */
export const HAND_OVER = {enter: 1.05, leave: 0.95};

/**
 * How well the disc of cluster `i` covers a view of `width` by `height` CSS pixels: the room from the view's centre to
 * the disc's rim, on the screen, over half the view's diagonal. At least 1 when all four corners lie inside the disc.
 * `overview` is the model's `overview` (`x`, `y`, `r` per node).
 */
export function coverage(overview, i, view, width, height) {
  return (overview.r[i] - Math.hypot(view.centreX - overview.x[i], view.centreY - overview.y[i])) * view.scale / (Math.hypot(width, height) / 2);
}

/** Merges thresholds given by a host with the defaults; `leave` never exceeds `enter` (else the two would flicker). */
export function thresholdsOf(given = {}) {
  const enter = given.enter ?? HAND_OVER.enter;
  return {enter, leave: Math.min(given.leave ?? HAND_OVER.leave, enter)};
}

/** Whether a hand-over may happen now: the host allows it and the overview shows a plain flat picture (not orbit, galaxy, lens). */
export function mayHandOver({enabled = true, paused = false, orbit = null, galaxy = false, lens = null} = {}) {
  return !!enabled && !paused && !orbit && !galaxy && !lens;
}

/**
 * The first candidate whose disc covers the view enough to hand over to its scene view, or null. `candidates` is a list
 * of {id, index} (the clusters drawn structured, in the order the host prefers), `index` the node's place in the model.
 */
export function enterDecision(overview, candidates, view, width, height, thresholds = HAND_OVER) {
  const {enter} = thresholdsOf(thresholds);
  for (const c of candidates) {
    if (c.index === undefined || c.index < 0) continue;
    if (coverage(overview, c.index, view, width, height) >= enter) return c;
  }
  return null;
}

/**
 * Whether the scene view hands back: the overview's view that matches the scene view's `view` has the disc cover the
 * view by less than `leave`. Returns that overview view then, else null.
 */
export function leaveDecision(model, i, scene, sceneView, width, height, thresholds = HAND_OVER) {
  const {leave} = thresholdsOf(thresholds);
  const back = overviewViewOf(model, i, scene, sceneView);
  return coverage(model.overview, i, back, width, height) >= leave ? null : back;
}

/**
 * Who draws. `state` is 'overview' (no scene view), 'entering' (the scene view is opening or fading in: both draw, the
 * overview underneath), 'scene' (the scene view covers the overview; the overview may rest), 'leaving' (the scene
 * view fades out over the overview). Pure bookkeeping for the host: which renderers must be drawing.
 */
export function drawersOf(state) {
  switch (state) {
    case 'scene': return {overview: false, scene: true};
    case 'entering': case 'leaving': return {overview: true, scene: true};
    default: return {overview: true, scene: false};
  }
}

/**
 * Whether a scene that was asked for under `requested` may still be applied now at `current`. A scene is stale when the
 * overview's revision moved on, or when the host says (`sceneRevision`) that the scene belongs to another revision. (A scene's own `revision` field is the snapshot's, not the overview's, and is not compared.) Stale
 * scenes are never applied silently: the viewer reports them (`onStale`).
 */
export function isStale({requested, current, sceneRevision}) {
  if (requested !== current) return true;
  return sceneRevision !== undefined && sceneRevision !== null && sceneRevision !== current;
}

/** The scene view's view that shows cluster `i`'s scene where the overview's `view` shows it (a hand-over moves nothing). */
export function toSceneView(model, i, scene, view) { return sceneViewOf(model, i, scene, view); }
/** The overview's view that shows the scene where the scene view's `view` shows it. */
export function toOverviewView(model, i, scene, view) { return overviewViewOf(model, i, scene, view); }

/** The view after a wheel step of `deltaY` at a pointer `(px, py)` measured from the view's centre in CSS pixels. */
export function zoomAt(view, px, py, deltaY, {minScale = 0.005, maxScale = 8} = {}) {
  const next = Math.max(minScale, Math.min(maxScale, view.scale * Math.exp(-deltaY * 0.002)));
  const wx = view.centreX + px / view.scale, wy = view.centreY + py / view.scale;
  return {centreX: wx - px / next, centreY: wy - py / next, scale: next};
}

/**
 * The view after two pointers moved from `from` to `to` (each [{x, y}, {x, y}] in CSS pixels measured from the view's
 * centre): the world points under the fingers stay under them (zoom by the change of their distance, pan by their midpoint).
 */
export function pinchView(view, from, to, {minScale = 0.005, maxScale = 8} = {}) {
  const d0 = Math.hypot(from[0].x - from[1].x, from[0].y - from[1].y), d1 = Math.hypot(to[0].x - to[1].x, to[0].y - to[1].y);
  if (d0 < 1e-6) return view;
  const scale = Math.max(minScale, Math.min(maxScale, view.scale * d1 / d0));
  const mx0 = (from[0].x + from[1].x) / 2, my0 = (from[0].y + from[1].y) / 2, mx1 = (to[0].x + to[1].x) / 2, my1 = (to[0].y + to[1].y) / 2;
  const wx = view.centreX + mx0 / view.scale, wy = view.centreY + my0 / view.scale;
  return {centreX: wx - mx1 / scale, centreY: wy - my1 / scale, scale};
}

/**
 * The view after a key, or null when the key is not a navigation key: arrows pan by a fifth of the view, `+`/`=` and `-`
 * zoom by 1.25 about the centre. `width` and `height` are the view's CSS size.
 */
export function keyView(view, key, width, height) {
  const step = 0.2;
  switch (key) {
    case 'ArrowLeft': return {...view, centreX: view.centreX - width * step / view.scale};
    case 'ArrowRight': return {...view, centreX: view.centreX + width * step / view.scale};
    case 'ArrowUp': return {...view, centreY: view.centreY - height * step / view.scale};
    case 'ArrowDown': return {...view, centreY: view.centreY + height * step / view.scale};
    case '+': case '=': return {...view, scale: view.scale * 1.25};
    case '-': case '_': return {...view, scale: view.scale / 1.25};
    default: return null;
  }
}
