// The galaxy section of the page (ADR 0047, section 9; ADR 0025; provisional): the WebGL overview in its galaxy style, with a camera tour
// that the scroll position drives. The camera (centre, zoom, orbit yaw and pitch) is a pure function of the position (`galaxyCameraAt`),
// so scrolling back plays the tour in reverse and one position always gives one camera. With reduced motion there is no orbit, no cosmic
// motion and no interpolation: the camera is the keyframe of the beat. Without WebGL the same answer is drawn as a static SVG overview.
// The section has the callbacks of story.js (`onBeat`, `onPosition`, `warm`, `release`), so the scroll controller treats both alike.
import {runOne, checkStep} from './tour.js';
import {ease} from './scroll.js';
import {drawOverview} from './views.js';
import {HOLD} from './glide.js';
import {overviewModel} from './vendor/viewer/overview.js';
import {createOverviewRenderer} from './vendor/viewer/overview-gl.js';

const lerp = (a, b, t) => a + (b - a) * t;
const round = (n, k = 1000) => Math.round(n * k) / k;

/**
 * The camera at `position` for `frames` (one `{x, y, zoom, yaw, pitch}` per beat). It holds the beat's frame for the first `hold` of the beat
 * and moves to the next over the rest, eased; the last beat holds. With `reduced` it is always the beat's frame and has no orbit (`yaw`, `pitch` 0).
 */
export function galaxyCameraAt(frames, position, {reduced = false, hold = HOLD} = {}) {
  const last = frames.length - 1;
  const beat = Math.min(last, Math.max(0, Math.floor(position)));
  const from = frames[beat];
  if (reduced) return {...from, yaw: 0, pitch: 0};
  if (beat === last || position - beat <= hold) return {...from};
  const t = ease((position - beat - hold) / (1 - hold)), to = frames[beat + 1];
  // The zoom moves as a ratio (a doubling takes as long as a halving).
  return {x: lerp(from.x, to.x, t), y: lerp(from.y, to.y, t), zoom: from.zoom * (to.zoom / from.zoom) ** t, yaw: lerp(from.yaw, to.yaw, t), pitch: lerp(from.pitch, to.pitch, t)};
}

/** The frames of a step's beats on `overview`: `camera.galaxy` = `{at: 'centre' | a node id, zoom, yaw, pitch}`; an id that is not drawn means the centre. */
export function galaxyFrames(step, overview) {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (let i = 0; i < overview.ids.length; i++) {
    x0 = Math.min(x0, overview.x[i] - overview.r[i]); x1 = Math.max(x1, overview.x[i] + overview.r[i]);
    y0 = Math.min(y0, overview.y[i] - overview.r[i]); y1 = Math.max(y1, overview.y[i] + overview.r[i]);
  }
  const centre = {x: (x0 + x1) / 2, y: (y0 + y1) / 2};
  return {
    extent: Math.max(x1 - x0, y1 - y0, 1),
    frames: step.beats.map(beat => {
      const g = beat.camera?.galaxy ?? {};
      const i = g.at && g.at !== 'centre' ? overview.ids.indexOf(g.at) : -1;
      return {...(i >= 0 ? {x: overview.x[i], y: overview.y[i]} : centre), zoom: g.zoom ?? 1, yaw: g.yaw ?? 0, pitch: g.pitch ?? 0};
    }),
  };
}

/** `[r, g, b, 1]` (0..1) of a computed CSS colour, or null. */
function rgbaOf(css) {
  const m = /^rgba?\(([^)]+)\)$/.exec(css) ?? /^color\(srgb ([^)]+)\)$/.exec(css);
  if (!m) return null;
  const v = m[1].split(/[ ,/]+/).filter(Boolean).map(Number);
  return (css.startsWith('color(') ? v.slice(0, 3) : v.slice(0, 3).map(x => x / 255)).concat(1);
}

/**
 * The runtime of the galaxy section. Same arguments and callbacks as `createStory` (story.js). `built` is `buildSection`'s result; its svg is
 * the static overview (the text view, and the drawing when WebGL is missing), a canvas beside it the galaxy.
 */
export function createGalaxyStory({step, record, graph, engine, reduced, built, look}) {
  const {section, beats, svg} = built;
  const stage = section.querySelector('.stage');
  const summary = section.querySelector('.summary');
  const text = section.querySelector('.text');
  const view = section.querySelector('.view');
  let answer = null, loading = null, failed = false;
  let overview = null, tour = null, renderer = null, canvas = null, labels = null, mode = null;   // mode: 'webgl' or 'svg'
  let position = 0, beat = -1, applied = '';
  const fail = error => { failed = true; summary.textContent = `This section failed: ${error?.message ?? error}`; stage.setAttribute('aria-busy', 'false'); };

  /** The answer (once), drawn as the static SVG (its text view, its summary) and, where the browser has WebGL, as the galaxy. */
  function load() {
    loading ??= (async () => {
      const g = await graph();
      answer = await runOne(engine.run, step, g, [], 0);
      const bad = checkStep(step, [answer]);
      if (bad.length) throw Error(bad[0]);
      overview = answer.overview;
      const drawn = drawOverview(svg, overview, {title: step.title, record, edgeStyle: 'rounded', reduced: reduced(), request: step.requests[0]});
      svg.classList.add('drawing'); svg.dataset.drawing = 'static';
      text.replaceChildren(...drawn.text);
      tour = galaxyFrames(step, overview);
      try {
        canvas = document.createElement('canvas'); canvas.className = 'galaxy'; canvas.tabIndex = 0; canvas.setAttribute('role', 'img');
        labels = document.createElement('canvas'); labels.className = 'galaxy-labels'; labels.setAttribute('aria-hidden', 'true');
        view.append(canvas, labels);
        renderer = createOverviewRenderer(canvas, overviewModel(overview), {labels, galaxy: true, background: backgroundOf()});
        mode = 'webgl';
        renderer.setNames({nodes: true, details: false});
        svg.setAttribute('hidden', '');
        const stats = overview.stats;
        summary.textContent = `The galaxy style of the overview (provisional, WebGL ${renderer.backend}): ${stats.nodes} of ${record.nodes.toLocaleString('en')} nodes (the node budget of the request), ${stats.containers} containers, ${stats.communities} communities, ${stats.edges} edges between the shown nodes, as glows and stars with faint lines. The camera follows the scroll position; the text view lists the nodes and the containers that are shut.`;
        canvas.setAttribute('aria-label', `${step.title}: the galaxy view of ${overview.ids.length} nodes; the camera follows the scroll position`);
        new ResizeObserver(() => { renderer?.resize(); applied = ''; apply(); }).observe(canvas);
      } catch (error) {
        // No WebGL (or the context could not be made): the static SVG overview, still, with the reason in the summary.
        canvas?.remove(); labels?.remove(); canvas = labels = renderer = null;
        mode = 'svg';
        svg.removeAttribute('hidden');
        const box = drawn.geometry.all;
        svg.setAttribute('viewBox', `${box.x} ${box.y} ${box.width} ${box.height}`);
        summary.textContent = `WebGL is not available here (${error?.message ?? error}), so the galaxy view is not drawn: this is the same answer as a static SVG overview, without the camera tour and without motion. ${drawn.summary}`;
      }
      stage.dataset.mode = mode;
    })();
    loading.catch(() => {});
    return loading;
  }

  // The tone of the page is the drawing's: a light background gives the galaxy in ink (overview-gl.js), a dark one in light.
  function backgroundOf() { return rgbaOf(getComputedStyle(view).backgroundColor) ?? undefined; }

  /** The camera for `position`, applied to the renderer (and written to `data-camera`: centre, zoom, yaw, pitch). */
  function apply() {
    if (!renderer || !tour || beat < 0) return;
    const r = reduced();
    const c = galaxyCameraAt(tour.frames, position, {reduced: r});
    const key = [c.x, c.y, c.zoom, c.yaw, c.pitch].map(v => round(v)).join(' ') + (r ? ' still' : '');
    if (key === applied) return;
    applied = key;
    const w = canvas.clientWidth, h = canvas.clientHeight;
    // zoom 1 shows the whole drawing (a little smaller than the canvas); the orbit's perspective needs room at the edges.
    renderer.setView({centreX: c.x, centreY: c.y, scale: 0.84 * Math.min(w, h) / tour.extent * c.zoom});
    renderer.setOrbit(r ? null : {yaw: c.yaw, pitch: c.pitch});
    // Cosmic motion (the idle breathing of the galaxy style) only where motion is wanted; the drawing at rest is a function of the position alone.
    if (r) { if (renderer.breathing) renderer.breathe(null, {fadeOut: 0}); } else renderer.breathe({amplitude: 0.06});
    stage.dataset.camera = key;
  }

  async function onBeat(b) {
    stage.setAttribute('aria-busy', 'true');
    try {
      await load();
      failed = false;
      beat = b;
      renderer?.resume?.();
      stage.dataset.beat = String(b);
      stage.setAttribute('aria-busy', 'false');
      if (mode === 'svg') stage.dataset.camera = 'static';
      applied = '';
      apply();
    } catch (error) { fail(error); }
  }
  function onPosition(p) { position = p; apply(); }
  function warm() { load().then(() => renderer?.resume?.()).catch(fail); }
  function release() { renderer?.pause(); }

  section.addEventListener('keydown', event => {
    if (event.key === 'Escape' && event.target === canvas) { section.querySelector('h2').focus({preventScroll: true}); }
  });
  // A theme change gives the canvas another background (and so the other tone of the galaxy); no request.
  document.addEventListener('themechange', () => requestAnimationFrame(() => { renderer?.setBackground(backgroundOf()); applied = ''; apply(); }));
  void look;
  return {id: step.id, element: section, beats, onBeat, onPosition, warm, release, get failed() { return failed; }, get answers() { return [answer]; }, get mode() { return mode; }};
}
