import {test} from 'node:test';
import assert from 'node:assert/strict';
import {overviewModel, sceneViewOf} from './overview.js';
import {createZoomViewer} from './zoom-viewer.js';

// The component with fake renderers: no DOM, no GPU. The decisions are tested in zoom-handover.test.mjs; here the
// wiring: hand-over, hand-back, caching, stale scenes, events, pause and destroy.
globalThis.requestAnimationFrame ??= fn => setTimeout(fn, 0);
const overview = {schemaVersion: 1, ids: ['c', 'a', 'b'], parent: [-1, 0, 0], x: [0, -4, 4], y: [0, 0, 0], r: [10, 2, 2], rootRadius: 12, edges: [], links: [0, 0, 0]};
const scene = {nodes: [{id: 'a', bounds: {x: 0, y: 0, width: 80, height: 60}}], routes: [], bounds: {x: 0, y: 0, width: 80, height: 60}};
const enough = 500 / 10 * 1.2; // scale at which the disc c covers an 800x600 view

function fakeElement() {
  const el = {style: {}, dataset: {}, children: [], listeners: {}, tabIndex: -1, clientWidth: 800, clientHeight: 600,
    append(c) { this.children.push(c); c.parent = this; }, remove() { this.parent && (this.parent.children = this.parent.children.filter(c => c !== this)); },
    addEventListener(t, f) { (this.listeners[t] ??= []).push(f); }, removeEventListener(t, f) { this.listeners[t] = (this.listeners[t] ?? []).filter(g => g !== f); },
    hasAttribute: () => false, getBoundingClientRect: () => ({left: 0, top: 0, width: 800, height: 600})};
  return el;
}
function setup(extra = {}) {
  const container = fakeElement(), canvas = fakeElement();
  canvas.parentElement = container;
  canvas.ownerDocument = {createElement: () => fakeElement()};
  const log = [];
  const deps = {
    createOverviewRenderer(c, model, opts) {
      const r = {model, view: {centreX: 0, centreY: 0, scale: 1}, paused: false, orbit: null, galaxy: false, lens: null, opts,
        setView(v) { this.view = {...v}; opts.onView?.(this.view); }, setStructured(m) { log.push('look:' + m); },
        pause() { this.paused = true; log.push('pause'); }, resume() { this.paused = false; log.push('resume'); }, destroy() { log.push('destroy'); }, resize() {}};
      return r;
    },
    bindOverviewNavigation: () => () => {},
    bindSceneNavigation: () => () => {},
    async openSceneView(host, sc, o) {
      const v = {view: {...o.view}, backend: 'webgl2', options: o, setView(next) { this.view = {...next}; o.onView(this.view, 'far'); }, destroy() { log.push('scene-destroy'); }, resize() {}};
      log.push('scene-open');
      return v;
    },
  };
  const events = [];
  const asked = [];
  const zoom = createZoomViewer(canvas, {
    overview: overviewModel(overview), candidates: () => ['c'], backend: {kind: 'webgl2'}, keyboard: false, pinch: false, deps,
    sceneFor: id => { asked.push(id); return scene; },
    onEnter: (id, info) => events.push(['enter', id, info.backend]), onLeave: (id, info) => events.push(['leave', id, info.reason]),
    onStale: info => events.push(['stale', info.clusterId, info.requested, info.current]), onView: (v, d) => events.push(['view', d]),
    ...extra, deps: {...deps, ...extra.deps},
  });
  return {zoom, container, canvas, log, events, asked};
}
const settle = () => new Promise(r => setTimeout(r, 10));

test('the overview starts and a covering view hands over to the scene view at the mapped view', async () => {
  const {zoom, container, events, log} = setup();
  assert.equal(zoom.state, 'overview');
  zoom.overview.setView({centreX: 0, centreY: 0, scale: 1});
  await settle();
  assert.equal(zoom.state, 'overview', 'a view that does not cover does not hand over');
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(zoom.state, 'scene');
  assert.equal(zoom.cluster, 'c');
  assert.deepEqual(events.find(e => e[0] === 'enter'), ['enter', 'c', 'webgl2']);
  assert.equal(container.children.length, 1);
  assert.equal(container.children[0].dataset.cluster, 'c');
  assert.deepEqual(zoom.sceneView.view, sceneViewOf(zoom.overview.model, 0, scene, {centreX: 0, centreY: 0, scale: enough}));
  assert.ok(log.includes('look:scene'));
  assert.deepEqual(zoom.drawers, {overview: false, scene: true});
});

test('zooming out in the scene view hands back at the matching overview view, with hysteresis', async () => {
  const {zoom, events, log} = setup();
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  const sv = zoom.sceneView;
  // 1.0 coverage is inside the hysteresis band: stays.
  sv.setView(sceneViewOf(zoom.overview.model, 0, scene, {centreX: 0, centreY: 0, scale: 500 / 10}));
  assert.equal(zoom.state, 'scene');
  sv.setView(sceneViewOf(zoom.overview.model, 0, scene, {centreX: 0, centreY: 0, scale: 500 / 10 * 0.9}));
  assert.equal(zoom.state, 'overview');
  assert.ok(Math.abs(zoom.overview.view.scale - 500 / 10 * 0.9) < 1e-9);
  assert.deepEqual(events.find(e => e[0] === 'leave'), ['leave', 'c', 'zoom-out']);
  await settle();
});

test('scenes are asked once per revision and cached', async () => {
  const {zoom, asked} = setup();
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  zoom.leave();
  await settle();
  assert.equal(zoom.state, 'overview', 'a hand-back by the host is not undone by the next view change');
  zoom.overview.setView({centreX: 0, centreY: 0, scale: 1});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(zoom.state, 'scene');
  assert.deepEqual(asked, ['c']);
  zoom.leave();
  zoom.setRevision(1);
  zoom.overview.setView({centreX: 0, centreY: 0, scale: 1});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.deepEqual(asked, ['c', 'c'], 'a new revision asks again');
});

test('a scene that arrives for an older revision is discarded and reported, never applied', async () => {
  let release;
  const {zoom, events} = setup({sceneFor: () => new Promise(r => { release = () => r(scene); })});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(zoom.state, 'overview', 'waiting for the host');
  zoom.setRevision(5);
  release();
  await settle();
  assert.equal(zoom.state, 'overview');
  assert.deepEqual(events.find(e => e[0] === 'stale'), ['stale', 'c', 0, 5]);
});

test('a scene the host places in another revision than the current one is discarded; its own snapshot revision is not compared', async () => {
  const {zoom, events} = setup({revision: 2, sceneFor: () => ({...scene, stamp: 1}), sceneRevision: s => s.stamp});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(zoom.state, 'overview');
  assert.deepEqual(events.find(e => e[0] === 'stale'), ['stale', 'c', 2, 2]);
  assert.equal(zoom.sceneView, null);
  const ok = setup({revision: 2, sceneFor: () => ({...scene, revision: 1}), sceneRevision: undefined});
  ok.zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(ok.zoom.state, 'scene', 'the scene\'s own snapshot revision does not matter');
});

test('a scene that arrives after the view moved away is not applied', async () => {
  let release;
  const {zoom, events} = setup({sceneFor: () => new Promise(r => { release = () => r(scene); })});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  zoom.overview.setView({centreX: 0, centreY: 0, scale: 1});
  release();
  await settle();
  assert.equal(zoom.state, 'overview');
  assert.equal(events.some(e => e[0] === 'enter'), false);
});

test('a new revision hands an open scene view back at once', async () => {
  const {zoom, events} = setup();
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  zoom.setRevision(1);
  assert.equal(zoom.state, 'overview');
  assert.deepEqual(events.find(e => e[0] === 'leave'), ['leave', 'c', 'stale']);
});

test('no hand-over when disabled, paused, or under the lens; none for clusters not offered', async () => {
  let on = false;
  const {zoom} = setup({enabled: () => on});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(zoom.state, 'overview');
  on = true;
  zoom.pause();
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough + 1});
  await settle();
  assert.equal(zoom.state, 'overview');
  zoom.resume();
  await settle();
  assert.equal(zoom.state, 'scene', 'resume looks at the view again');
  const other = setup({candidates: () => []});
  other.zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(other.zoom.state, 'overview');
});

test('pause stops the overview and resume restarts it; the scene view keeps it paused once covering', async () => {
  const {zoom, log} = setup();
  zoom.pause();
  assert.equal(zoom.overview.paused, true);
  zoom.resume();
  assert.equal(zoom.overview.paused, false);
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await new Promise(r => setTimeout(r, 260));
  assert.equal(zoom.overview.paused, true, 'the overview rests under the scene view');
  zoom.pause(); zoom.resume();
  assert.equal(zoom.overview.paused, true, 'resume does not wake it under the scene view');
  zoom.leave();
  assert.equal(zoom.overview.paused, false);
  assert.ok(log.includes('pause'));
});

test('select and hover come with the cluster id, destroy releases everything', async () => {
  const picked = [];
  const {zoom, container, log} = setup({onSelect: (id, i) => picked.push(['select', id, i]), onHover: (id, i) => picked.push(['hover', id, i])});
  const nav = [];
  const {zoom: z2} = setup({deps: {bindOverviewNavigation: (c, r, h) => { nav.push(h); return () => {}; }}, onSelect: (id, i) => picked.push(['select', id, i]), onHover: (id, i) => picked.push(['hover', id, i])});
  nav[0].onClick(1, {}); nav[0].onHover(2, {}); nav[0].onClick(-1, {});
  assert.deepEqual(picked, [['select', 'a', 1], ['hover', 'b', 2], ['select', null, -1]]);
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  zoom.destroy();
  assert.equal(container.children.length, 0);
  assert.ok(log.includes('scene-destroy') && log.includes('destroy'));
  assert.equal(zoom.overview, null);
  zoom.destroy();
  z2.destroy();
});

const deferred = () => { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return {promise, resolve, reject}; };

test('enter(id): destroy during a pending sceneFor applies nothing and does not throw', async () => {
  const d = deferred();
  const {zoom, container} = setup({sceneFor: () => d.promise});
  const result = zoom.enter('c');
  zoom.destroy();
  d.resolve(scene);
  assert.equal(await result, false);
  assert.equal(container.children.length, 0);
});

test('enter(id): setOverview during the await does not hand over on the new overview', async () => {
  const d = deferred();
  const {zoom, container, events} = setup({sceneFor: () => d.promise});
  const result = zoom.enter('c');
  zoom.setOverview(overviewModel(overview));
  d.resolve(scene);
  assert.equal(await result, false);
  assert.equal(zoom.state, 'overview');
  assert.equal(container.children.length, 0);
  assert.equal(events.some(e => e[0] === 'enter'), false);
});

test('enter(id) honours enabled and a revision change; overlapping enters open one scene view', async () => {
  let on = false;
  const a = setup({enabled: () => on});
  assert.equal(await a.zoom.enter('c'), false);
  on = true;
  const d = deferred();
  const b = setup({sceneFor: () => d.promise});
  const first = b.zoom.enter('c'), second = b.zoom.enter('c');
  b.zoom.setRevision(3);
  d.resolve(scene);
  assert.deepEqual(await Promise.all([first, second]), [false, false], 'a scene of an older revision is not applied');
  const c = setup();
  const both = await Promise.all([c.zoom.enter('c'), c.zoom.enter('c')]);
  assert.deepEqual(both, [true, false]);
  assert.equal(c.container.children.length, 1);
  assert.equal(c.events.filter(e => e[0] === 'enter').length, 1);
  c.zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(c.container.children.length, 1, 'the decision does not open a second one');
});

test('decide() and enter(id) together never both enter', async () => {
  const d = deferred();
  const {zoom, container, events} = setup({sceneFor: () => d.promise});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough}); // decide() waits for the host
  const api = zoom.enter('c');
  d.resolve(scene);
  assert.equal(await api, false);
  await settle();
  assert.equal(zoom.state, 'scene');
  assert.equal(container.children.length, 1);
  assert.equal(events.filter(e => e[0] === 'enter').length, 1);
});

test('leave and setRevision while the scene view is still opening keep the overview view', async () => {
  const gate = deferred();
  const {zoom, container, events, log} = setup({deps: {openSceneView: async () => { await gate.promise; log.push('opened'); return {view: {centreX: 0, centreY: 0, scale: 1}, backend: 'webgl2', setView() {}, destroy() { log.push('scene-destroy'); }, resize() {}}; }}});
  zoom.overview.setView({centreX: 0.5, centreY: 0.5, scale: enough});
  await settle();
  assert.equal(zoom.state, 'entering');
  zoom.leave();
  assert.deepEqual(zoom.overview.view, {centreX: 0.5, centreY: 0.5, scale: enough}, 'no jump to a view of a scene view that is not there');
  assert.equal(zoom.state, 'overview');
  gate.resolve();
  await settle();
  assert.ok(log.includes('scene-destroy'), 'the late scene view is destroyed');
  assert.equal(container.children.length, 0);
  assert.equal(events.some(e => e[0] === 'enter'), false);
  const again = setup({deps: {openSceneView: () => new Promise(() => {})}});
  again.zoom.overview.setView({centreX: 0.5, centreY: 0.5, scale: enough});
  await settle();
  again.zoom.setRevision(9);
  assert.deepEqual(again.zoom.overview.view, {centreX: 0.5, centreY: 0.5, scale: enough});
});

test('a missing or failing scene is asked once per revision, until invalidate', async () => {
  let calls = 0, errors = 0;
  const {zoom} = setup({sceneFor: () => { calls++; return undefined; }, onError: () => errors++});
  for (let k = 0; k < 4; k++) { zoom.overview.setView({centreX: 0, centreY: 0, scale: enough + k}); await settle(); }
  assert.equal(calls, 1);
  zoom.invalidate('c');
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough + 9});
  await settle();
  assert.equal(calls, 2);
  zoom.setRevision(1);
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough + 10});
  await settle();
  assert.equal(calls, 3);
  let failing = 0;
  const f = setup({sceneFor: () => { failing++; throw new Error('boom'); }, onError: () => errors++});
  for (let k = 0; k < 3; k++) { f.zoom.overview.setView({centreX: 0, centreY: 0, scale: enough + k}); await settle(); }
  assert.equal(failing, 1);
  assert.equal(errors, 1);
});

test('invalidate drops the in-flight fetch: the old answer is not cached or applied', async () => {
  const fetches = [];
  const {zoom, events} = setup({sceneFor: () => { const d = deferred(); fetches.push(d); return d.promise; }});
  const first = zoom.enter('c');
  await settle();
  zoom.invalidate('c');
  fetches[0].resolve({...scene, old: true});
  assert.equal(await first, false);
  assert.ok(events.some(e => e[0] === 'stale'), 'reported, not silent');
  assert.equal(zoom.state, 'overview');
  const second = zoom.enter('c');
  await settle();
  assert.equal(fetches.length, 2, 'the old answer was not cached');
  fetches[1].resolve({...scene, fresh: true});
  assert.equal(await second, true);
});

test('setOverview with an open scene view emits onLeave replaced and clears the cache', async () => {
  let calls = 0;
  const {zoom, events, container} = setup({sceneFor: () => { calls++; return scene; }});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  zoom.setOverview(overviewModel(overview));
  assert.deepEqual(events.find(e => e[0] === 'leave'), ['leave', 'c', 'replaced']);
  assert.equal(container.children.length, 0);
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  assert.equal(calls, 2, 'a new overview asks again, also at the same revision');
});

test('the scene host takes no input while it fades in or out; pinch sets touch-action', async () => {
  const {zoom, container, canvas} = setup({pinch: true});
  assert.equal(canvas.style.touchAction, 'none');
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  const host = container.children[0];
  assert.equal(host.style.pointerEvents, '', 'once the scene view covers it, it takes input');
  assert.equal(host.style.touchAction, 'none');
  zoom.leave();
  assert.equal(host.style.pointerEvents, 'none');
  await new Promise(r => setTimeout(r, 260));
});

test('keys work while the scene view is shown, only for the canvas and the host', async () => {
  const {zoom, container, canvas} = setup({keyboard: true});
  zoom.overview.setView({centreX: 0, centreY: 0, scale: enough});
  await settle();
  const host = container.children[0];
  const press = target => container.listeners.keydown.forEach(f => f({key: '+', target, preventDefault() {}}));
  const before = zoom.sceneView.view.scale;
  press(host);
  assert.ok(zoom.sceneView.view.scale > before);
  const other = zoom.sceneView.view.scale;
  press({tagName: 'BUTTON'});
  assert.equal(zoom.sceneView.view.scale, other, 'keys from other elements are not taken');
  assert.equal(host.tabIndex, 0);
  zoom.destroy();
});
