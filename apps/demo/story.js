// One story section of the scrolling page (ADR 0047, section 9): its markup, its requests and its camera. The scroll controller
// (scroll.js) tells it which beat the page settled on and where in the beats it is; this file turns that into engine requests (once per
// beat, cached by request, dropped when the beat has changed) and into a drawing and a viewBox. Provisional.
import {runOne, closure, checkStep} from './tour.js';
import {cameraAt, cameraMoved, boundsOf, fitAspect, viewBoxOf} from './scroll.js';
import {drawScene, drawOverview, drawScope, el} from './views.js';
import {glideAt, glidePairs, HOLD} from './glide.js';
import {renderSvg} from './vendor/viewer/svg.js';
import {metroLinksSheet} from './explorer-style.js';
import {decorate} from './diagrams.js';
import {renderDecisionTable, hoverCoupling} from './vendor/viewer/cause-effect.js';
import {sceneTransition} from './vendor/viewer/scene-transition.js';

const GITHUB = 'https://github.com/intentweave/arqlet/blob/main/';

/** The markup of a section, from its step: heading, a sticky stage with the drawing, one caption per beat, the text, the data. */
export function buildSection(step, index, record) {
  const id = step.id;
  const beats = step.beats.map((beat, k) => el('article', {class: 'beat', 'data-beat': String(k), id: `${id}-b${k}`, tabindex: '-1'},
    el('p', {class: 'caption', text: beat.caption}),
    ...(k === 0 ? [el('p', {class: 'limits note', text: `Limits: ${step.limits}`})] : []),
    el('div', {class: 'beat-nav', role: 'group', 'aria-label': `Beats of ${step.title}`},
      el('button', {type: 'button', 'data-go': 'prev', text: 'Previous beat'}), el('button', {type: 'button', 'data-go': 'next', text: 'Next beat'}))));
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('class', 'canvas'); svg.setAttribute('role', 'img'); svg.setAttribute('tabindex', '0'); svg.setAttribute('aria-label', step.title);
  const rows = [['Name', record.title], ['Kind', record.origin === 'generated' ? 'Generated (synthetic), seeded' : 'Hand-authored'], ['Source', record.source], ['Licence', record.licence],
    ['In the file', `${record.nodes.toLocaleString('en')} nodes, ${record.edges.toLocaleString('en')} edges`], ['SHA-256', `${record.sha256.slice(0, 16)}...`], ['Note', record.note]];
  const section = el('section', {id, class: 'story', 'data-section': id, 'aria-labelledby': `${id}-title`},
    el('div', {class: 'stage-head'}, el('h2', {id: `${id}-title`, tabindex: '-1', text: `${index + 1}. ${step.title}`}), ...(step.provisional ? [el('span', {class: 'badge', text: 'Provisional'})] : [])),
    el('div', {class: 'story-grid'},
      el('div', {class: 'stage', 'data-section': id, 'data-beat': '0', 'data-camera': '', 'aria-busy': 'false'},
        el('div', {class: 'view'}, svg),
        ...(step.view?.decor ? [el('div', {class: 'diagram-table', hidden: ''})] : []),
        ...(step.view?.style === 'liquid' ? [el('div', {class: 'style-toggle', role: 'group', 'aria-label': 'Edge style'},
          el('button', {type: 'button', 'data-style': 'rounded', 'aria-pressed': 'false', text: 'Rounded routes'}),
          el('button', {type: 'button', 'data-style': 'liquid', 'aria-pressed': 'true', text: 'Liquid bridges'}),
          el('button', {type: 'button', 'data-style': 'bundled', 'aria-pressed': 'false', text: 'Bundled'}))] : []),
        el('p', {class: 'summary', role: 'status', 'aria-live': 'polite'})),
      el('div', {class: 'beats'}, ...beats)),
    el('details', {class: 'text-view'}, el('summary', {text: 'Result as text'}), el('div', {class: 'text'})),
    el('p', {class: 'doc'}, 'Defined in ', el('a', {href: GITHUB + step.doc, text: step.doc}), step.provisional ? ' (provisional, opt-in).' : '.'),
    el('details', {class: 'data'}, el('summary', {text: 'Data'}), el('dl', {}, ...rows.flatMap(([k, v]) => [el('dt', {text: k}), el('dd', {text: v})]))));
  return {section, beats, svg};
}

/**
 * The runtime of one section. `engine` = {run, openSession}; `graph()` gives the dataset (fetched once); `reduced()` says whether motion is reduced.
 * Returns `{id, element, beats, onBeat, onPosition, warm, release}`: the scroll controller's callbacks.
 */
export function createStory({step, record, graph, engine, reduced, built, look}) {
  const {section, beats, svg: firstSvg} = built;
  const stage = section.querySelector('.stage');
  const summary = section.querySelector('.summary');
  const tableHost = section.querySelector('.diagram-table');
  const text = section.querySelector('.text');
  const view = section.querySelector('.view');
  const answers = new Array(step.requests.length).fill(undefined);
  let dataset = null;       // the dataset, once fetched (a diagram's decoration reads what the file holds besides the graph)
  let chain = Promise.resolve();
  let session = null;       // {run, close} while the section holds a session, or null
  let lost = false;         // a session that was closed: a request not yet answered needs the earlier ones again
  let token = 0;            // a newer beat or visit overtakes an older computation; its answer is dropped, never drawn
  let beat = -1;            // the beat on screen
  let failed = false;
  const drawings = new Map();   // key -> {svg, geometry, summary, text}: each distinct drawing is kept, so a revisit shows the same drawing
  let shown = null;
  let shownShow = null;         // the show of the drawing on screen (a fold makes one the beats do not list)
  let edgeStyle = 'liquid';     // the style toggle of a liquid section (#1097, #1109): liquid bridges (the default since #1058), the rounded routes of #1090 or hierarchical bundling
  let applied = null;
  let manual = null;
  const keyframes = [];

  // --- Requests: in order, cached by index, dropped when the beat that wanted them has changed ----------------------------
  async function ensureSession() {
    if (!step.session || session) return;
    const opened = await engine.openSession();
    if (!opened.ok) throw Error(opened.error ?? 'the engine could not open a session');
    session = opened;
    lost = false;
  }
  /** Answers for `indices` (and what they refer to), or false when `mine` is no longer the current visit. */
  function need(indices, mine) {
    const work = chain.then(async () => {
      const wanted = [...new Set(indices.flatMap(i => closure(step, i)))].sort((a, b) => a - b);
      const missing = wanted.filter(i => answers[i] === undefined);
      if (!missing.length) return true;
      const g = await graph();
      dataset = g;
      if (step.session) {
        await ensureSession();
        // A session that was closed has lost its state: the earlier requests run again, and only the missing answers are kept.
        const upTo = Math.max(...missing);
        const replay = lost ? [...Array(upTo + 1).keys()] : missing;
        lost = false;
        const scratch = [];
        for (const i of replay) {
          if (mine !== undefined && mine !== token) return false;
          scratch[i] = answers[i] !== undefined && !missing.includes(i) ? answers[i] : await runOne(session.run, step, g, scratch, i, engine.run);
          if (answers[i] === undefined) answers[i] = scratch[i];
        }
        return true;
      }
      for (const i of missing) {
        if (mine !== undefined && mine !== token) return false;
        answers[i] = await runOne(engine.run, step, g, answers, i);
      }
      return true;
    });
    chain = work.catch(() => {});
    return work;
  }

  // --- Drawings -----------------------------------------------------------------------------------------------------------
  // The sheet of a beat that shows the same scene in the viewer's metro preset (provisional); its colours are CSS variables, so a theme change redraws nothing.
  const metro = metroLinksSheet();
  const metroSheet = () => metro;
  const showOf = b => step.beats[b].show;
  const keyOf = show => show.scene !== undefined ? `scene:${show.scene}:${show.before ?? ''}:${show.refused ?? ''}:${show.highlight ?? ''}:${show.mark ?? ''}${show.style ? ':' + show.style : ''}${show.with ? ':with' + show.with.join('-') : ''}` : show.overview !== undefined ? `overview:${show.overview}` : `scope:${show.scope}`;
  // A show can be drawn when every answer it names is there (a beat's highlight and refusal come after its scene).
  const have = show => [show.scene ?? show.overview ?? show.scope, show.highlight, show.refused, show.before, show.mark, ...(show.with ?? [])].every(i => i === undefined ? true : answers[i] !== undefined) && (show.scene ?? show.overview ?? show.scope) !== undefined;
  const sceneOf = i => answers[i].scene;

  function drawing(show) {
    const key = keyOf(show);
    if (drawings.has(key)) return drawings.get(key);
    const svg = drawings.size === 0 ? firstSvg : firstSvg.cloneNode(false);
    svg.replaceChildren(); svg.removeAttribute('viewBox');
    let result;
    const title = step.title;
    if (show.scene !== undefined && step.view.type === 'scene') {
      const hitsAnswer = show.highlight === undefined ? null : answers[show.highlight];
      // A diagram type (section diagram-types): the page lays the host's marks and its style preset over the engine's scene (diagrams.js); the layout stays the engine's.
      const decorName = show.decor ?? step.view.decor?.[show.scene];
      const decor = decorName ? decorate(decorName, {scene: sceneOf(show.scene), sheet: look.sheetOf(step.id), dataset, answers, show}) : null;
      result = drawScene(svg, decor?.scene ?? sceneOf(show.scene), {title, nodeCount: decor?.nodeCount ?? record.nodes + (show.before === undefined ? 0 : 1), before: show.before === undefined ? undefined : sceneOf(show.before),
        hulls: !!step.view.hulls?.includes(show.scene), note: step.view.notes?.[show.scene], refused: show.refused === undefined ? undefined : answers[show.refused], revision: show.before === undefined ? undefined : answers[show.scene - 1]?.snapshot?.revision, sheet: decor?.sheet ?? (show.style === 'metro' ? metroSheet() : look.sheetOf(step.id)), grouped: step.view.grouped,
        hits: hitsAnswer ? Object.values(hitsAnswer.shown?.nodes ?? {}).filter(Boolean) : show.mark === undefined ? [] : [answers[show.mark].node.shownAs],
        query: hitsAnswer ? {answer: hitsAnswer, text: step.requests[show.highlight].query} : undefined, ...(step.view.fold ? {onCompartment: foldCompartment} : {})});
      delete svg.dataset.preset;
      if (decor) {
        svg.dataset.preset = decor.preset;
        result.summary += ` ${decor.summary}`;
        result.text.push(...decor.text.map(t => el('p', {text: t})));
        if (decor.table) {
          // Hovering a column of the table lights its path in this drawing (hoverCoupling); the drawing is redrawn in place, with the camera kept.
          const plain = decor.scene, sheet = decor.sheet, host = el('div');
          const redraw = overlay => { const box = svg.getAttribute('viewBox'); renderSvg(svg, overlay?.scene ?? plain, {document, style: overlay?.style ?? sheet}); if (box) svg.setAttribute('viewBox', box); };
          renderDecisionTable(host, decor.table, {onHover: hoverCoupling(plain, decor.table, redraw, {base: sheet})}); result.table = host.firstChild; result.table.setAttribute('aria-label', decor.tableLabel); }
      }
      // A beat that marks a node (the `details` answer, #1058): what the engine says about it goes into the summary and the text view.
      if (show.mark !== undefined) {
        const n = answers[show.mark].node;
        result.summary += ` Details of ${n.label ?? n.id} (the engine's answer, provisional): kind ${n.kind}, in ${n.parents.join(' inside ')}, shown as the box ${n.shownAs}, ${n.incoming} incoming and ${n.outgoing} outgoing edges, ${n.children} children${n.properties ? '' : ', no properties'}.`;
        result.text.push(el('p', {text: `Details of ${n.id}: ${JSON.stringify(n)}`}));
      }
    } else if (show.overview !== undefined) {
      result = drawOverview(svg, answers[show.overview].overview, {title, record, subgraph: step.view.subgraph, edgeStyle: step.view.style === 'liquid' ? edgeStyle : 'rounded', reduced: reduced(), request: step.requests[show.overview]});
    } else {
      const open = show.scope;
      result = drawScope(svg, sceneOf(open), answers[open], {title, anchor: step.requests[0].scope.anchors[0], before: open > 0 ? sceneOf(open - 1) : undefined, sheet: look.sheetOf(step.id)});
    }
    svg.classList.add('drawing');
    svg.dataset.drawing = key;
    svg.setAttribute('hidden', '');
    const entry = {svg, ...result};
    drawings.set(key, entry);
    if (svg.parentNode !== view) view.append(svg);
    return entry;
  }
  function swapTo(show) {
    const next = drawing(show);
    const was = shown;
    // An SVG element has no `hidden` property: the attribute is set, and demo.css hides it.
    for (const d of drawings.values()) d.svg.toggleAttribute('hidden', d !== next || gliding);
    if (was && was !== next && !reduced()) { next.svg.classList.remove('swap'); void next.svg.getBoundingClientRect(); next.svg.classList.add('swap'); }
    shown = next; shownShow = show;
    summary.textContent = next.summary;
    if (tableHost) { tableHost.replaceChildren(...(next.table ? [next.table] : [])); tableHost.toggleAttribute('hidden', !next.table); }
    text.replaceChildren(...next.text.map(n => n.cloneNode(true)));
    return next;
  }

  // A click on the fold marker of a compartment (#1150, provisional): one `measure` with foldCompartments on the snapshot that drew the box on show
  // (a stale revision is refused by the engine and said in the summary), then its scene; the answers go after the step's own, and the drawing replaces the one on show.
  let folding = false;
  async function foldCompartment(nodeId, compartment, folded) {
    const base = shownShow?.scene, snapshot = base === undefined ? undefined : answers[base - 1]?.snapshot;
    if (!snapshot || folding) return;
    folding = true;
    const mine = token;
    try {
      const folds = await engine.run({op: 'measure', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, foldCompartments: {[nodeId]: {[compartment]: !folded}}});
      if (mine !== token) return;
      if (!folds.ok) { summary.textContent = `The engine refused the fold: ${folds.error}`; return; }
      const drawn = await engine.run({op: 'scene', snapshot: folds.snapshot});
      if (mine !== token) return;
      if (!drawn.ok) { summary.textContent = `The engine refused the scene: ${drawn.error}`; return; }
      const k = Math.max(answers.length, step.requests.length);
      answers[k] = folds; answers[k + 1] = drawn;
      swapTo({scene: k + 1, decor: shownShow.decor ?? step.view.decor?.[base]});
      stage.dataset.folded = `${nodeId}:${compartment}:${!folded}`;
      applied = null; applyCamera(lastPosition);
    } catch (error) {
      if (mine === token) summary.textContent = `The fold failed: ${error?.message ?? error}`;
    } finally { folding = false; }
  }

  // --- Camera --------------------------------------------------------------------------------------------------------------
  function target(spec, drawingNow, show) {
    const g = drawingNow.geometry;
    const aspect = (() => { const r = view.getBoundingClientRect(); return r.width > 0 && r.height > 0 ? r.width / r.height : 1.5; })();
    let box;
    if (spec.all) box = g.all;
    else {
      let rects = [];
      if (spec.nodes) rects = spec.nodes.map(id => g.node(id)).filter(Boolean);
      if (spec.added && show.before !== undefined) {
        const was = new Set(sceneOf(show.before).nodes.map(n => n.id));
        rects.push(...g.ids.filter(id => !was.has(id)).map(id => g.node(id)).filter(Boolean));
      }
      if (spec.edge) { const r = g.edge(...spec.edge); if (r) rects = [r]; }
      if (spec.hits && show.highlight !== undefined) rects = Object.values(answers[show.highlight].shown?.nodes ?? {}).filter(Boolean).map(id => g.node(id)).filter(Boolean);
      box = boundsOf(rects, spec.edge ? 0.6 : 0.25, 20) ?? g.all;
      // Never closer than a quarter of the whole drawing: a single box alone says nothing about where it is.
      const w = Math.max(box.width, g.all.width * 0.25), h = Math.max(box.height, g.all.height * 0.25);
      box = {x: box.x + box.width / 2 - w / 2, y: box.y + box.height / 2 - h / 2, width: w, height: h};
    }
    return fitAspect(box, aspect);
  }
  function setKeyframe(b) {
    const show = showOf(b);
    if (!have(show) || (show.scope !== undefined && answers[show.scope] === undefined)) return;
    const entry = drawings.get(keyOf(show)) ?? drawing(show);
    keyframes[b] = target(step.beats[b].camera, entry, show);
  }
  function applyCamera(position) {
    if (beat < 0 || manual) return;
    const frames = step.beats.map((_, b) => keyframes[b] ?? keyframes[b - 1] ?? keyframes[beat]);
    if (!frames[beat]) return;
    // The camera stays on the beat's box for the first HOLD of the beat, as the drawing at rest does (glide.js): the caption is read at the middle of its
    // beat (0.5), and a camera that already moves toward the next beat's box would crop a drawing that `camera.all` should show whole.
    const box = cameraAt(frames.map(f => f ?? frames[beat]), position, {reduced: reduced(), hold: HOLD});
    const visible = glide(position);
    if (cameraMoved(applied, box)) {
      applied = box;
      visible.setAttribute('viewBox', viewBoxOf(box));
      stage.dataset.camera = viewBoxOf(box);
    }
  }

  // --- Transitions: between two beats whose drawings are two scenes of one graph (ADR 0047, 9.8; glide.js says where the page is) -------
  const pairs = new Set(glidePairs(step.beats));
  let frameSvg = null;       // the svg that shows the intermediate scenes; hidden while the page is at rest
  let gliding = false;
  let framed = null;         // the key of the frame on show: a position that gives the same frame draws nothing
  const transitions = new Map();
  const sceneOfShow = show => sceneOf(show.scene ?? show.scope);
  function transitionOf(from) {
    if (!transitions.has(from)) {
      // No alignment: the two answers are drawn in their own coordinates, as the camera's keyframes are (a layout moves its boxes, not its origin).
      transitions.set(from, sceneTransition(sceneOfShow(showOf(from)), sceneOfShow(showOf(from + 1)), {align: 'none', routes: 'orthogonal'}));
    }
    return transitions.get(from);
  }
  function endGlide() {
    if (!gliding) return;
    gliding = false; framed = null; applied = null;
    frameSvg?.setAttribute('hidden', '');
    if (shown) shown.svg.removeAttribute('hidden');
  }
  /** The svg that shows the drawing now (and gets the camera): the frame while a transition is on, else the drawing at rest. */
  function glide(position) {
    const g = pairs.size && shown ? glideAt(position, beat, {last: step.beats.length - 1, reduced: reduced()}) : null;
    if (!g || !pairs.has(g.from) || !have(showOf(g.from)) || !have(showOf(g.to))) { endGlide(); return shown.svg; }
    if (!frameSvg) {
      frameSvg = firstSvg.cloneNode(false);
      frameSvg.replaceChildren(); frameSvg.removeAttribute('viewBox');
      frameSvg.setAttribute('class', 'drawing transition'); frameSvg.setAttribute('aria-hidden', 'true'); frameSvg.removeAttribute('tabindex'); frameSvg.removeAttribute('role');
      frameSvg.dataset.drawing = 'transition';
      view.append(frameSvg);
    }
    if (!gliding) { gliding = true; applied = null; for (const d of drawings.values()) d.svg.setAttribute('hidden', ''); frameSvg.removeAttribute('hidden'); }
    const key = `${g.from}:${g.t}:${look.sheetNameOf(step.id)}`;
    if (key !== framed) {
      framed = key;
      frameSvg.dataset.glide = `${g.from}>${g.to}@${g.t.toFixed(3)}`;
      // `keyed`: only the elements whose markup changed are replaced.
      renderSvg(frameSvg, transitionOf(g.from).at(g.t), {document, style: look.sheetOf(step.id), keyed: true});
      frameSvg.removeAttribute('width'); frameSvg.removeAttribute('height');
      // renderSvg sets the frame's own bounds as the viewBox: keep the camera's, or a camera that holds still would show the whole drawing for a moment.
      if (applied) frameSvg.setAttribute('viewBox', viewBoxOf(applied));
    }
    return frameSvg;
  }

  // --- The scroll controller's callbacks ---------------------------------------------------------------------------------------
  async function onBeat(b) {
    const mine = ++token;
    manual = null;
    delete stage.dataset.folded;
    const spec = step.beats[b];
    stage.setAttribute('aria-busy', 'true');
    try {
      if (!(await need(spec.needs, mine))) return;
      if (mine !== token) return;
      // The answers of a checked step must hold; a refusal that the step expects is part of its checks.
      const have_ = step.checks.filter(c => answers[Number(String(c.at).split('.')[0])] !== undefined);
      const bad = checkStep({...step, checks: have_}, answers);
      if (bad.length) { failed = true; summary.textContent = `This section failed: ${bad[0]}`; stage.setAttribute('aria-busy', 'false'); return; }
      failed = false;
      beat = b;
      swapTo(spec.show);
      for (const k of step.beats.keys()) if (have(showOf(k))) setKeyframe(k);
      applied = null;
      stage.dataset.beat = String(b);
      stage.setAttribute('aria-busy', 'false');
      applyCamera(Math.floor(lastPosition) === b ? lastPosition : b);
      afterShown(spec, mine);
      // The position may already be past a switch of this beat (a drill-down at its middle): look again now that the beat is on screen.
      if (spec.switch) onPosition(lastPosition);
    } catch (error) {
      if (mine === token) { failed = true; summary.textContent = `This section failed: ${error?.message ?? error}`; stage.setAttribute('aria-busy', 'false'); }
    }
  }
  // After a beat is on screen: what it prefetches, when the engine is idle.
  function afterShown(spec, mine) {
    if (!spec.prefetch) return;
    need(spec.prefetch, mine).then(ok => {
      if (!ok || mine !== token) return;
      for (const k of step.beats.keys()) if (have(showOf(k))) setKeyframe(k);
      // The ready signal of the prefetch: the answers the beat on screen prefetches are in (the walk waits for it).
      stage.dataset.ahead = String(beat);
      // The answer a drill-down was waiting for may be the one just fetched.
      if (spec.switch) onPosition(lastPosition);
    }).catch(() => {});
  }
  let lastPosition = 0;
  async function onPosition(position) {
    lastPosition = position;
    const b = Math.floor(position);
    // A drill-down: past the middle of the beat the second answer replaces the first (fired once, usually already cached).
    const spec = step.beats[Math.min(b, step.beats.length - 1)];
    if (spec.switch && beat === b && shown) {
      const progress = position - b;
      const wanted = progress >= spec.switch.at ? spec.switch.show : spec.show;
      if (keyOf(wanted) !== shown.svg.dataset.drawing) {
        const mine = token;
        if (have(wanted) || (await need(spec.switch.needs, mine))) {
          if (mine === token && have(wanted)) { swapTo(wanted); setKeyframe(beat); applied = null; }
        }
      }
    }
    applyCamera(position);
  }
  function warm() { need(step.warm ?? [], undefined).catch(() => {}); }
  function release() {
    if (!session) return;
    const s = session; session = null; lost = true;
    s.close();
  }
  // Keys on the graphic: + and - zoom, arrows pan, Escape hands the focus back to the heading (the camera's own position is the page's).
  const canvasKeys = event => {
    const target = event.target;
    if (!target.matches?.('svg.drawing')) return;
    if (event.key === 'Escape') { section.querySelector('h2').focus({preventScroll: true}); manual = null; applied = null; onPositionNow(); return; }
    const box = manual ?? applied;
    if (!box || event.ctrlKey || event.metaKey || event.altKey) return;
    const k = {'+': 0.8, '=': 0.8, '-': 1.25, '_': 1.25}[event.key];
    let next = null;
    if (k) next = {x: box.x + box.width * (1 - k) / 2, y: box.y + box.height * (1 - k) / 2, width: box.width * k, height: box.height * k};
    const step_ = {ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1]}[event.key];
    if (step_) next = {...box, x: box.x + step_[0] * box.width * 0.1, y: box.y + step_[1] * box.height * 0.1};
    if (!next) return;
    event.preventDefault();
    manual = next;
    shown.svg.setAttribute('viewBox', viewBoxOf(next));
    stage.dataset.camera = viewBoxOf(next);
  };
  const onPositionNow = () => applyCamera(lastPosition);
  section.addEventListener('keydown', canvasKeys);
  // The theme (and the style toggle) changes the drawing: the drawings are made again from the answers held (no request), at once, with no fade.
  function redraw() {
    if (!shown) return;
    transitions.clear(); endGlide();
    for (const d of drawings.values()) if (d.svg !== firstSvg) d.svg.remove();
    drawings.clear(); shown = null; applied = null;
    if (beat >= 0) { swapTo(showOf(beat)); for (const k of step.beats.keys()) if (have(showOf(k))) setKeyframe(k); applyCamera(lastPosition); }
  }
  document.addEventListener('themechange', redraw);
  for (const button of section.querySelectorAll('.style-toggle button')) button.addEventListener('click', () => {
    const chosen = button.dataset.style;
    for (const other of section.querySelectorAll('.style-toggle button')) other.setAttribute('aria-pressed', String(other === button));
    if (chosen === edgeStyle) return;
    edgeStyle = chosen;
    redraw();
  });
  return {id: step.id, element: section, beats, onBeat, onPosition, warm, release, get failed() { return failed; }, get answers() { return answers; }};
}
