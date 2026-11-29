import {test} from 'node:test';
import assert from 'node:assert/strict';
import {overviewModel, sceneViewOf, overviewViewOf} from './overview.js';
import {HAND_OVER, coverage, thresholdsOf, mayHandOver, enterDecision, leaveDecision, drawersOf, isStale, toSceneView, toOverviewView, zoomAt, pinchView, keyView} from './zoom-handover.js';

const overview = {
  schemaVersion: 1, ids: ['c', 'a', 'b', 'd'], parent: [-1, 0, 0, -1],
  x: [0, -4, 4, 100], y: [0, 0, 0, 0], r: [10, 2, 2, 8], rootRadius: 120, edges: [], links: [0, 0, 0, 0],
};
const model = overviewModel(overview);
const scene = {nodes: [{id: 'a', bounds: {x: 0, y: 0, width: 80, height: 60}}], routes: [], bounds: {x: 0, y: 0, width: 80, height: 60}};
const W = 800, H = 600; // half diagonal 500

test('coverage is 1 when the view corners lie in the disc and falls with the offset', () => {
  // A scale at which half the diagonal is exactly the disc's radius.
  const scale = 500 / 10;
  assert.ok(Math.abs(coverage(overview, 0, {centreX: 0, centreY: 0, scale}, W, H) - 1) < 1e-12);
  assert.ok(coverage(overview, 0, {centreX: 5, centreY: 0, scale}, W, H) < 0.51);
  assert.ok(coverage(overview, 0, {centreX: 0, centreY: 0, scale: scale * 2}, W, H) > 1.99);
  assert.ok(coverage(overview, 3, {centreX: 0, centreY: 0, scale}, W, H) < 0, 'a disc far away does not cover');
});

test('the thresholds have a hysteresis and leave never exceeds enter', () => {
  assert.deepEqual(thresholdsOf(), HAND_OVER);
  assert.ok(HAND_OVER.leave < HAND_OVER.enter);
  assert.deepEqual(thresholdsOf({enter: 1.2}), {enter: 1.2, leave: 0.95});
  assert.deepEqual(thresholdsOf({enter: 0.9}), {enter: 0.9, leave: 0.9});
});

test('a hand-over needs the host, no pause and a flat plain picture', () => {
  assert.equal(mayHandOver(), true);
  assert.equal(mayHandOver({enabled: false}), false);
  assert.equal(mayHandOver({paused: true}), false);
  assert.equal(mayHandOver({orbit: {yaw: 1}}), false);
  assert.equal(mayHandOver({galaxy: true}), false);
  assert.equal(mayHandOver({lens: {radius: 1}}), false);
});

test('the first candidate that covers the view is entered, and only from 1.05', () => {
  const candidates = [{id: 'd', index: 3}, {id: 'c', index: 0}, {id: 'zz', index: undefined}];
  const at = scale => enterDecision(overview, candidates, {centreX: 0, centreY: 0, scale}, W, H);
  assert.equal(at(500 / 10 * 1.04), null, 'just below the enter threshold');
  assert.equal(at(500 / 10 * 1.05)?.id, 'c');
  assert.equal(enterDecision(overview, [], {centreX: 0, centreY: 0, scale: 1000}, W, H), null);
});

test('the scene view hands back below 0.95 of the matching coverage, not before (hysteresis)', () => {
  // The scene view's view that matches an overview view at a given coverage.
  const sceneAt = coverageWanted => {
    const scale = 500 / 10 * coverageWanted;
    return sceneViewOf(model, 0, scene, {centreX: 0, centreY: 0, scale});
  };
  assert.equal(leaveDecision(model, 0, scene, sceneAt(1.05), W, H), null);
  assert.equal(leaveDecision(model, 0, scene, sceneAt(0.96), W, H), null, 'between leave and enter the scene view stays');
  const back = leaveDecision(model, 0, scene, sceneAt(0.9), W, H);
  assert.ok(back);
  assert.ok(Math.abs(back.scale - 500 / 10 * 0.9) < 1e-9, 'the overview takes back at the matching view');
});

test('the views map exactly in both directions', () => {
  const v = {centreX: 3, centreY: -2, scale: 7};
  const s = toSceneView(model, 0, scene, v);
  assert.deepEqual(s, sceneViewOf(model, 0, scene, v));
  const o = toOverviewView(model, 0, scene, s);
  assert.deepEqual(o, overviewViewOf(model, 0, scene, s));
  for (const k of ['centreX', 'centreY', 'scale']) assert.ok(Math.abs(o[k] - v[k]) < 1e-9);
});

test('who draws in each state', () => {
  assert.deepEqual(drawersOf('overview'), {overview: true, scene: false});
  assert.deepEqual(drawersOf('entering'), {overview: true, scene: true});
  assert.deepEqual(drawersOf('scene'), {overview: false, scene: true});
  assert.deepEqual(drawersOf('leaving'), {overview: true, scene: true});
});

test('a scene is stale when its request or the host-stated revision is not the current one', () => {
  assert.equal(isStale({requested: 3, current: 3}), false);
  assert.equal(isStale({requested: 3, current: 3, sceneRevision: null}), false);
  assert.equal(isStale({requested: 2, current: 3}), true);
  assert.equal(isStale({requested: 3, current: 3, sceneRevision: 3}), false);
  assert.equal(isStale({requested: 3, current: 3, sceneRevision: 2}), true);
  assert.equal(isStale({requested: 3, current: 3, sceneRevision: 4}), true);
});

test('wheel zoom keeps the world point under the pointer', () => {
  const v = {centreX: 10, centreY: 20, scale: 2};
  const next = zoomAt(v, 100, -50, -300);
  assert.ok(next.scale > v.scale);
  const before = [v.centreX + 100 / v.scale, v.centreY - 50 / v.scale], after = [next.centreX + 100 / next.scale, next.centreY - 50 / next.scale];
  assert.ok(Math.abs(before[0] - after[0]) < 1e-9 && Math.abs(before[1] - after[1]) < 1e-9);
  assert.equal(zoomAt(v, 0, 0, -1e6).scale, 8);
});

test('a pinch keeps the world points under the fingers', () => {
  const v = {centreX: 5, centreY: 5, scale: 1};
  const from = [{x: -50, y: 0}, {x: 50, y: 0}], to = [{x: -100, y: 10}, {x: 120, y: 10}];
  const next = pinchView(v, from, to);
  assert.ok(Math.abs(next.scale - 220 / 100) < 1e-9);
  for (let k = 0; k < 2; k++) {
    const w = [v.centreX + from[k].x / v.scale, v.centreY + from[k].y / v.scale];
    const at = [next.centreX + to[k].x / next.scale, next.centreY + to[k].y / next.scale];
    assert.ok(Math.abs(w[0] - at[0]) < 1e-9 && Math.abs(w[1] - at[1]) < 1e-9);
  }
  assert.deepEqual(pinchView(v, [{x: 1, y: 1}, {x: 1, y: 1}], to), v);
});

test('keys pan and zoom, others are left alone', () => {
  const v = {centreX: 0, centreY: 0, scale: 2};
  assert.equal(keyView(v, 'ArrowRight', 800, 600).centreX, 80);
  assert.equal(keyView(v, 'ArrowUp', 800, 600).centreY, -60);
  assert.equal(keyView(v, '+', 800, 600).scale, 2.5);
  assert.equal(keyView(v, '-', 800, 600).scale, 1.6);
  assert.equal(keyView(v, 'a', 800, 600), null);
});
