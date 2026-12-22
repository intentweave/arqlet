// The force section of the page (ADR 0047, section 9; ADR 0060, issue 888; provisional): the visitor watches the force simulation cool and pushes it.
// The engine holds the view in a session and answers frames of the operation `simulate` (positions only: the box centres); the page owns the clock,
// asks for a few steps per animation frame, one request at a time, and draws each frame (boxes, and straight lines between their centres: a frame has
// no routes). When the simulation has cooled, `rest` finishes it (overlaps resolved, edges routed at right angles) and the page draws that scene.
// Dragging a box (mouse, touch, or arrow keys on a focused box) pins it, sets alphaTarget (as d3 does) and reheats; letting go cools it again.
// Every answer is checked against the generation of the page's own run, the simulation's id and the revision and layout version it was asked on, so
// an answer that no longer belongs to what is on screen is dropped, never drawn. The loop stops when the section is not on screen.
// The section has the callbacks of story.js (`onBeat`, `onPosition`, `warm`, `release`), so the scroll controller treats all sections alike.
import {runOne, checkStep} from './tour.js';
import {el} from './views.js';
import {STEPS_PER_FRAME, STEPS_PER_CALL, DRAG_ALPHA, KEY_STEP, sequence, clampInto, clipToBox} from './force-math.js';

const SVG = 'http://www.w3.org/2000/svg';
const svgEl = (tag, attrs = {}, text) => {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
};
const round = n => Math.round(n * 100) / 100;
/** The smallest box that holds the boxes `a` and `b` ({x, y, width, height}). */
const unionOf = (a, b) => { const x = Math.min(a.x, b.x), y = Math.min(a.y, b.y); return {x, y, width: Math.max(a.x + a.width, b.x + b.width) - x, height: Math.max(a.y + a.height, b.y + b.height) - y}; };
/** The simulation never ends by the engine's own step limit while the visitor holds a box. */
const MAX_STEPS = 20000;


/** The runtime of the force section. Same arguments as `createStory` (story.js). */
export function createForceStory({step, record, graph, engine, reduced, built}) {
  const {section, beats, svg} = built;
  const stage = section.querySelector('.stage');
  const summary = section.querySelector('.summary');
  const text = section.querySelector('.text');
  const view = section.querySelector('.view');
  svg.removeAttribute('tabindex'); svg.setAttribute('role', 'group'); svg.classList.add('drawing', 'force');
  svg.dataset.drawing = 'force';
  svg.setAttribute('aria-label', `${step.title}: a drawing of ${record.nodes} boxes. Each box can be moved with the pointer or the arrow keys.`);

  // --- The controls and the readout -------------------------------------------------------------------------------------------
  const playButton = el('button', {type: 'button', 'data-force': 'play', text: 'Play'});
  const resetButton = el('button', {type: 'button', 'data-force': 'reset', text: 'Reset'});
  const readout = el('span', {class: 'force-readout', 'aria-hidden': 'true', text: ''});
  const bar = el('div', {class: 'force-controls', role: 'group', 'aria-label': 'Simulation'}, playButton, resetButton, readout);
  stage.insertBefore(bar, summary);
  const status = (message) => { summary.textContent = message; };

  // --- State -----------------------------------------------------------------------------------------------------------------
  let session = null;       // {run, close} while the section holds a session
  let loading = null;
  let failed = false;
  let answers = [];         // the import and the scene
  let known = null;         // {revision, layoutVersion} of the view the engine holds, as of the last answer
  let g = null;             // the dataset
  const boxes = new Map();  // id -> {id, label, w, h, g (element), at: {x, y}}
  let order = [];           // ids in the engine's box order (sorted), the order of a frame's columns
  let area = null;          // the box the drawing may use: the first layout's bounds, grown
  let uniquePairs = [];     // [{source, target, reverse}]: the edges as the live frames draw them
  let edgeLayer = null, boxLayer = null, lines = null;
  let mode = 'idle';        // 'idle' (the first drawing) | 'running' | 'settled'
  let epoch = 0;            // a reset, a release or a newer play overtakes an older run: its answers are dropped
  let sim = null;           // {id, ids, step, alpha, state} of the simulation the engine holds for this epoch
  let loop = null;          // the promise of the running loop, or null
  let visible = false, beat = -1, played = false;
  let queue = [];           // inputs for the next step call
  const held = new Set();   // ids of the boxes the visitor holds
  let releaseTimer = 0;
  let drag = null;          // {id, pointer, dx, dy}
  const stats = {frames: 0, calls: 0, drops: 0, rests: 0};

  const alive = mine => mine === epoch;
  const fail = error => { failed = true; status(`This section failed: ${error?.message ?? error}`); stage.setAttribute('aria-busy', 'false'); };
  const expected = () => known ? {expectedRevision: known.revision, expectedLayoutVersion: known.layoutVersion} : {};
  const call = request => { stats.calls++; return session.run({op: 'simulate', ...request, ...expected()}); };
  const raf = () => new Promise(resolve => requestAnimationFrame(() => resolve()));
  const later = () => new Promise(resolve => setTimeout(resolve, 0));
  const setMode = next => { mode = next; stage.dataset.mode = next; };
  const publish = () => {
    stage.dataset.simState = sim ? sim.state : 'none';
    stage.dataset.alpha = sim ? String(round(sim.alpha)) : '';
    stage.dataset.simStep = sim ? String(sim.step) : '';
    stage.dataset.frames = String(stats.frames);
    readout.textContent = sim ? `step ${sim.step}, alpha ${sim.alpha.toFixed(3)}, ${sim.state}` : '';
  };

  // --- The session and the first drawing --------------------------------------------------------------------------------------
  /** Opens the session and imports the view (once); the drawing of the first scene. */
  function load() {
    loading ??= (async () => {
      g ??= await graph();
      const opened = await engine.openSession();
      if (!opened.ok) throw Error(opened.error ?? 'the engine could not open a session');
      session = opened;
      answers = [];
      for (const i of step.requests.keys()) answers[i] = await runOne(session.run, step, g, answers, i, engine.run);
      const bad = checkStep(step, answers);
      if (bad.length) throw Error(bad[0]);
      known = {revision: answers[0].revision, layoutVersion: answers[0].layoutVersion};
      buildDrawing(answers[1].scene);
      showScene(answers[1].scene);
      setMode('idle');
      status(`The settled drawing of ${boxes.size} boxes, as the engine laid it out (organic strategy, edges at right angles). Press Play, or scroll on, and the page scatters the boxes and lets the simulation cool.`);
    })();
    loading.catch(error => { loading = null; fail(error); });
    return loading;
  }

  // --- The drawing -----------------------------------------------------------------------------------------------------------
  function buildDrawing(scene) {
    svg.replaceChildren();
    const defs = svgEl('defs');
    const marker = svgEl('marker', {id: 'force-arrow', viewBox: '0 0 10 10', refX: '9', refY: '5', markerWidth: '22', markerHeight: '22', orient: 'auto-start-reverse', markerUnits: 'userSpaceOnUse'});
    marker.append(svgEl('path', {d: 'M0 0 L10 5 L0 10 z', class: 'force-arrow'}));
    defs.append(marker);
    edgeLayer = svgEl('g', {class: 'force-edges', 'aria-hidden': 'true'});
    boxLayer = svgEl('g', {class: 'force-boxes'});
    svg.append(defs, edgeLayer, boxLayer);
    boxes.clear();
    for (const n of scene.nodes) {
      const w = n.bounds.width, h = n.bounds.height;
      const at = {x: n.bounds.x + w / 2, y: n.bounds.y + h / 2};
      const label = n.label ?? n.id;
      const group = svgEl('g', {class: 'force-box', 'data-node-id': n.id, tabindex: '0', role: 'button', 'aria-roledescription': 'movable box',
        'aria-label': `${label}. Drag it, or press the arrow keys to move it.`});
      group.append(svgEl('rect', {x: String(-w / 2), y: String(-h / 2), width: String(w), height: String(h), rx: '6'}), svgEl('text', {x: '0', y: '0', class: 'force-label'}, label));
      boxLayer.append(group);
      boxes.set(n.id, {id: n.id, label, w, h, at, el: group, kind: n.kind});
      group.addEventListener('pointerdown', event => onPointerDown(event, n.id));
      group.addEventListener('keydown', event => onKey(event, n.id));
    }
    order = [...boxes.keys()].sort();
    // The viewBox: the first drawing and room around it for the scatter and for dragging.
    const b = scene.bounds ?? {x: 0, y: 0, width: 100, height: 100};
    const pad = Math.max(b.width, b.height) * 0.15;
    setArea({x: b.x - pad, y: b.y - pad, width: b.width + 2 * pad, height: b.height + 2 * pad});
    // The edges as the live frames draw them: one line for each ordered pair of different boxes (parallel edges share a line, a self-loop has none).
    const seen = new Set();
    uniquePairs = [];
    for (const e of g.edges) {
      if (e.source === e.target || !boxes.has(e.source) || !boxes.has(e.target) || seen.has(`${e.source}>${e.target}`)) continue;
      seen.add(`${e.source}>${e.target}`);
      uniquePairs.push({source: e.source, target: e.target});
    }
    for (const p of uniquePairs) p.reverse = seen.has(`${p.target}>${p.source}`);
    lines = null;
  }
  function setArea(next) {
    area = next;
    svg.setAttribute('viewBox', `${round(area.x)} ${round(area.y)} ${round(area.width)} ${round(area.height)}`);
    stage.dataset.camera = svg.getAttribute('viewBox');
  }
  function placeBoxes() {
    for (const b of boxes.values()) b.el.setAttribute('transform', `translate(${round(b.at.x)} ${round(b.at.y)})`);
  }
  /** Straight lines between the centres, clipped at the boxes: the drawing of a frame. */
  function drawLines() {
    if (!lines) {
      edgeLayer.replaceChildren();
      lines = uniquePairs.map(p => { const line = svgEl('line', {class: 'force-line', 'marker-end': 'url(#force-arrow)'}); line.dataset.source = p.source; line.dataset.target = p.target; edgeLayer.append(line); return {p, line}; });
    }
    for (const {p, line} of lines) {
      const a = boxes.get(p.source), b = boxes.get(p.target);
      let from = a.at, to = b.at;
      if (p.reverse) { // a pair with edges both ways: the two lines run side by side
        const dx = b.at.x - a.at.x, dy = b.at.y - a.at.y, len = Math.hypot(dx, dy) || 1, o = 4;
        from = {x: a.at.x - dy / len * o, y: a.at.y + dx / len * o}; to = {x: b.at.x - dy / len * o, y: b.at.y + dx / len * o};
      }
      const start = clipToBox(to, from, {w: a.w / 2, h: a.h / 2}, 0), end = clipToBox(from, to, {w: b.w / 2, h: b.h / 2}, 2);
      line.setAttribute('x1', String(round(start.x))); line.setAttribute('y1', String(round(start.y)));
      line.setAttribute('x2', String(round(end.x))); line.setAttribute('y2', String(round(end.y)));
    }
  }
  /** The engine's scene: the boxes where it put them, the routes it drew. */
  function showScene(scene) {
    for (const n of scene.nodes) {
      const b = boxes.get(n.id);
      if (b) b.at = {x: n.bounds.x + n.bounds.width / 2, y: n.bounds.y + n.bounds.height / 2};
    }
    placeBoxes();
    lines = null;
    edgeLayer.replaceChildren(...scene.routes.map(r => {
      const path = svgEl('polyline', {class: 'force-route', points: r.points.map(p => `${round(p.x)},${round(p.y)}`).join(' '), 'marker-end': 'url(#force-arrow)', fill: 'none'});
      path.dataset.routeId = r.id;
      return path;
    }));
    svg.dataset.drawn = 'routes';
    const rows = [...boxes.values()].sort((a, b) => a.label.localeCompare(b.label));
    text.replaceChildren(el('p', {text: `${rows.length} boxes and ${scene.routes.length} edge routes (the engine's scene). Positions are box centres in layout units.`}),
      el('table', {}, el('thead', {}, el('tr', {}, ...['Box', 'Kind', 'x', 'y'].map(c => el('th', {text: c})))),
        el('tbody', {}, ...rows.map(r => el('tr', {}, el('td', {text: r.label}), el('td', {text: r.kind ?? ''}), el('td', {text: String(Math.round(r.at.x))}), el('td', {text: String(Math.round(r.at.y))}))))));
  }
  function showFrame(frame) {
    if (frame.ids) order = frame.ids;
    for (let k = 0; k < order.length; k++) {
      const b = boxes.get(order[k]);
      if (b) b.at = {x: frame.x[k], y: frame.y[k]};
    }
    // The forces may push the drawing past the area: the view grows to hold every box (it never shrinks while the simulation runs).
    let grown = area;
    for (const b of boxes.values()) grown = unionOf(grown, {x: b.at.x - b.w / 2 - 12, y: b.at.y - b.h / 2 - 12, width: b.w + 24, height: b.h + 24});
    if (grown !== area) setArea(grown);
    placeBoxes();
    drawLines();
    svg.dataset.drawn = 'frame';
    stats.frames++;
  }

  // --- The simulation -----------------------------------------------------------------------------------------------------------
  /** Takes an answer if it is a frame of this run's simulation; a refusal ends the simulation and says why. */
  function accept(a, mine) {
    if (!alive(mine)) { stats.drops++; return false; }
    if (!a.ok) {
      stats.drops++;
      sim = null; publish();
      setMode(mode === 'running' ? 'idle' : mode);
      status(`The engine refused the request (${a.error}): ${a.message ?? 'the view changed, or the simulation ended'}. The drawing stays as it is; Reset starts again.`);
      return false;
    }
    if (sim && a.id !== sim.id) { stats.drops++; return false; }
    if (a.revision !== known.revision || a.layoutVersion !== known.layoutVersion) { stats.drops++; return false; }
    return true;
  }
  async function start(mine) {
    const a = await call({action: 'start', replace: true, options: {maxSteps: MAX_STEPS}});
    if (!alive(mine)) return false;
    if (!a.ok) { accept(a, mine); return false; }
    sim = {id: a.id, step: a.step, alpha: a.alpha, state: a.state};
    if (a.ids) order = a.ids;
    return true;
  }
  /** Scatter inputs: every box pinned to a place of the area and let go at the same step (the engine applies both before it steps). */
  function scatterInputs() {
    const next = sequence(20261222);
    const inputs = [];
    for (const id of order) {
      const b = boxes.get(id);
      const at = clampInto({x: area.x + next() * area.width, y: area.y + next() * area.height}, area, b.w / 2 + 10, b.h / 2 + 10);
      inputs.push({pin: {node: id, x: round(at.x), y: round(at.y)}}, {release: id});
    }
    return inputs;
  }
  /** The loop: one request in flight, one animation frame between two requests; it ends when the simulation has cooled (then the finish), when the run is overtaken, or when the section is off screen. */
  async function runLoop(mine) {
    const animate = !reduced();
    try {
      while (alive(mine) && sim && visible && !document.hidden) {
        if (!animate && held.size) break;   // reduced motion: nothing is stepped while a box is held; the loop starts again at release
        await (animate ? raf() : later());
        if (!alive(mine) || !sim || !visible || document.hidden) break;
        const inputs = queue; queue = [];
        const a = await call({action: 'step', id: sim.id, steps: animate ? STEPS_PER_FRAME : STEPS_PER_CALL, inputs});
        if (!accept(a, mine)) break;
        sim = {id: a.id, step: a.step, alpha: a.alpha, state: a.state};
        publish();
        if (animate || (a.state === 'cooled' && !held.size)) showFrame(a);
        if (a.state === 'cooled' && !held.size && !queue.length) { await finish(mine); break; }
      }
    } catch (error) { if (alive(mine)) fail(error); }
    finally { if (alive(mine)) stage.setAttribute('aria-busy', 'false'); }
  }
  /** The finish: the engine resolves the overlaps and routes the edges at right angles; the page draws its scene. */
  async function finish(mine) {
    const a = await call({action: 'rest', id: sim.id});
    if (!alive(mine)) { stats.drops++; return; }
    if (!a.ok) {
      status(`The simulation cooled; the engine refused to finish it (${a.error}: ${a.message ?? ''}). The last frame stays on screen.`);
      return;
    }
    stats.rests++;
    known = {revision: a.revision, layoutVersion: a.layoutVersion};
    const steps = sim.step;
    sim = null; publish();
    // The finish keeps the drawing's origin, so it may move the whole drawing: the area moves with it (and grows to hold the scene).
    const [dx, dy] = a.rest?.shift ?? [0, 0];
    setArea(unionOf({...area, x: area.x + dx, y: area.y + dy}, a.scene.bounds));
    showScene(a.scene);
    setMode('settled');
    const r = a.rest ?? {};
    status(`Settled after ${steps} steps. The engine finished the simulation: ${r.boxesMoved ?? 0} of ${boxes.size} boxes moved to resolve conflicts (the farthest by ${Math.round(r.farthestMove ?? 0)} layout units), and the edges are routed at right angles. Drag a box to heat it up again.`);
  }
  /** Starts a run (a simulation from the layout the engine holds) and its loop. `scatter`: begin from a scattered start. */
  async function begin({scatter}) {
    await load();
    if (failed) return;
    const mine = ++epoch;
    clearTimeout(releaseTimer);
    queue = []; held.clear(); drag = null;
    setMode('running');
    stage.setAttribute('aria-busy', 'true');
    played = true;
    const gone = loop; if (gone) await gone;
    if (!alive(mine)) return;
    if (!(await start(mine))) { stage.setAttribute('aria-busy', 'false'); return; }
    if (scatter) queue = scatterInputs();
    status(reduced() ? 'The simulation runs to rest; with reduced motion the page shows only the settled drawing.' : 'The simulation runs: the page asks for a few steps at a time and draws each frame. Boxes are drawn with straight lines between their centres while it runs.');
    publish();
    if (!reduced()) showFrame({x: order.map(id => boxes.get(id).at.x), y: order.map(id => boxes.get(id).at.y)});
    kick(mine);
  }
  function kick(mine = epoch) {
    if (loop || !sim || !alive(mine)) return;
    if (reduced() && held.size) return;
    const p = runLoop(mine);
    loop = p;
    p.finally(() => { if (loop === p) loop = null; });
  }

  // --- Pushing a box -----------------------------------------------------------------------------------------------------------
  /** A box is held: the engine pins it where the visitor puts it, and the simulation is held warm (alphaTarget) and reheated. */
  async function hold(id) {
    await load();
    if (failed) return false;
    clearTimeout(releaseTimer);
    if (!sim) {
      // A settled drawing: a new simulation from the layout the engine holds, reheated at once so it starts warm, not hot.
      const mine = ++epoch;
      if (loop) await loop;
      queue = [];
      stage.setAttribute('aria-busy', 'true');
      if (!(await start(mine))) { stage.setAttribute('aria-busy', 'false'); return false; }
      setMode('running'); played = true;
      publish();
    }
    if (!held.size) queue.push({options: {alphaTarget: DRAG_ALPHA}}, {reheat: DRAG_ALPHA});
    held.add(id);
    status(`${boxes.get(id).label} is held: the simulation heats up and the other boxes move around it. Let go and it cools.`);
    return true;
  }
  function pinAt(id, at) {
    const b = boxes.get(id);
    const p = clampInto(at, area, b.w / 2, b.h / 2);
    b.at = p; // the held box is drawn where it is put, at once
    placeBoxes();
    if (lines) drawLines();
    queue = queue.filter(i => !(i.pin && i.pin.node === id));
    queue.push({pin: {node: id, x: round(p.x), y: round(p.y)}});
  }
  function letGo(id) {
    if (!held.delete(id)) return;
    queue.push({release: id});
    if (!held.size) queue.push({options: {alphaTarget: 0}});
    if (!held.size) status(`${boxes.get(id).label} is let go: the simulation cools again.`);
    kick();
  }
  const toLayout = event => {
    const m = svg.getScreenCTM();
    if (!m) return null;
    const p = new DOMPoint(event.clientX, event.clientY).matrixTransform(m.inverse());
    return {x: p.x, y: p.y};
  };
  async function onPointerDown(event, id) {
    if (failed || (event.pointerType === 'mouse' && event.button !== 0) || drag) return;
    event.preventDefault();
    const target = event.currentTarget, pointer = event.pointerId;
    const start = toLayout(event);
    if (!start) return;
    drag = {id, pointer, dx: boxes.get(id).at.x - start.x, dy: boxes.get(id).at.y - start.y, pending: true};
    try { target.setPointerCapture(pointer); } catch { /* a synthetic pointer has nothing to capture */ }
    target.focus({preventScroll: true});
    const mine = drag;
    const ok = await hold(id);
    if (!ok || drag !== mine) { if (ok && drag !== mine) letGo(id); return; }
    mine.pending = false;
    pinAt(id, {x: start.x + mine.dx, y: start.y + mine.dy});
    kick();
  }
  function onPointerMove(event) {
    if (!drag || drag.pending || event.pointerId !== drag.pointer) return;
    const p = toLayout(event);
    if (!p) return;
    pinAt(drag.id, {x: p.x + drag.dx, y: p.y + drag.dy});
  }
  function onPointerUp(event) {
    if (!drag || event.pointerId !== drag.pointer) return;
    const {id, pending} = drag;
    drag = null;
    if (!pending) letGo(id);
  }
  svg.addEventListener('pointermove', onPointerMove);
  svg.addEventListener('pointerup', onPointerUp);
  svg.addEventListener('pointercancel', onPointerUp);
  async function onKey(event, id) {
    const d = {ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1]}[event.key];
    if (!d || event.ctrlKey || event.metaKey || event.altKey || failed) return;
    event.preventDefault();
    event.stopPropagation();
    if (!(await hold(id))) return;
    const b = boxes.get(id);
    pinAt(id, {x: b.at.x + d[0] * KEY_STEP, y: b.at.y + d[1] * KEY_STEP});
    // The key is "let go" when no arrow key has been pressed for a moment.
    clearTimeout(releaseTimer);
    releaseTimer = setTimeout(() => letGo(id), 500);
    kick();
  }

  // --- Controls ------------------------------------------------------------------------------------------------------------------
  playButton.addEventListener('click', () => { begin({scatter: true}).catch(fail); });
  async function reset() {
    epoch++;
    clearTimeout(releaseTimer);
    queue = []; held.clear(); drag = null; sim = null;
    const gone = loop; if (gone) await gone;
    loop = null; played = false;
    loading = null;
    session?.close(); session = null;
    stage.setAttribute('aria-busy', 'true');
    publish();
    await load();
    stage.setAttribute('aria-busy', 'false');
  }
  resetButton.addEventListener('click', () => { reset().catch(fail); });

  // --- The scroll controller's callbacks ------------------------------------------------------------------------------------------
  // The loop runs only while the section is on screen (and the tab is visible); it goes on from where it was when the section comes back.
  const watcher = new IntersectionObserver(entries => {
    visible = entries.some(e => e.isIntersecting);
    stage.dataset.onScreen = String(visible);
    if (visible) kick();
  });
  watcher.observe(section);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) kick(); });

  async function onBeat(b) {
    beat = b;
    stage.setAttribute('aria-busy', 'true');
    try {
      await load();
      if (failed) return;
      stage.dataset.beat = String(b);
      stage.dataset.camera = svg.getAttribute('viewBox') ?? '';
      stage.setAttribute('aria-busy', mode === 'running' ? 'true' : 'false');
      if (b >= 1 && !played && mode === 'idle') begin({scatter: true}).catch(fail);
    } catch (error) { fail(error); }
  }
  function onPosition() {}
  function warm() { load().catch(() => {}); }
  // Two screens away: the loop stops (it has stopped already when the section left the screen) and the session is closed; the first drawing is shown again on return.
  function release() {
    if (!session) return;
    epoch++;
    clearTimeout(releaseTimer);
    queue = []; held.clear(); drag = null; sim = null; played = false;
    const s = session; session = null; loading = null; loop = null;
    s.close();
    publish();
  }
  return {id: step.id, element: section, beats, onBeat, onPosition, warm, release, get failed() { return failed; }, get answers() { return answers; }, get stats() { return {...stats}; }, get mode() { return mode; }};
}
