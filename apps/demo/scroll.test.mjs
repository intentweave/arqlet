// Tests of the scroll controller's pure parts (scroll.js, ADR 0047 section 9.3): the position from caption rectangles, the beat tracker
// (dwell and hysteresis: a fast scroll settles nothing, a boundary does not flicker) and the camera (a function of the position, a jump
// with reduced motion). Run with `node --test apps/demo/scroll.test.mjs`.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {positionOf, createBeatTracker, boundsOf, fitAspect, cameraAt, cameraMoved, viewBoxOf, DWELL_MS} from './scroll.js';

const rects = [{top: 0, bottom: 400}, {top: 500, bottom: 900}, {top: 1000, bottom: 1400}];

test('the position is the beat and the progress inside it, clamped at both ends', () => {
  assert.equal(positionOf(rects, -50), 0);
  assert.equal(positionOf(rects, 200), 0.5);
  assert.equal(positionOf(rects, 700), 1.5);
  assert.ok(positionOf(rects, 450) >= 0.999 && positionOf(rects, 450) < 1.01 || Math.floor(positionOf(rects, 450)) === 0, 'the gap belongs to the earlier beat');
  assert.equal(Math.floor(positionOf(rects, 450)), 0);
  assert.equal(Math.floor(positionOf(rects, 5000)), 2);
  assert.equal(positionOf([], 10), 0);
});

test('a beat settles only after the dwell; a fast scroll settles nothing', () => {
  const settled = [];
  const t = createBeatTracker({onSettle: b => settled.push(b)});
  // A fast scroll through three beats in 60 ms: no beat holds for the dwell.
  t.update(0.2, 0); t.update(1.5, 20); t.update(2.5, 40); t.update(2.6, 60);
  assert.deepEqual(settled, []);
  // It stops on beat 2 and holds.
  t.update(2.6, 40 + DWELL_MS - 1);
  assert.deepEqual(settled, []);
  t.update(2.6, 40 + DWELL_MS);
  assert.deepEqual(settled, [2]);
  assert.equal(t.settled, 2);
});

test('hysteresis: a position just across a boundary does not change the beat', () => {
  const t = createBeatTracker({});
  t.update(1.5, 0);
  assert.equal(t.beat, 1);
  assert.equal(t.update(2.05, 10).beat, 1, 'within 10% of the border: stays');
  assert.equal(t.update(0.95, 20).beat, 1);
  assert.equal(t.update(2.2, 30).beat, 2, 'beyond the hysteresis: changes');
  assert.equal(t.update(1.95, 40).beat, 2, 'and does not flicker back');
});

test('with a dwell of zero (reduced motion) a beat settles at once', () => {
  const settled = [];
  const t = createBeatTracker({onSettle: b => settled.push(b)});
  t.update(0, 0, 0); t.update(1.2, 1, 0);
  assert.deepEqual(settled, [0, 1]);
});

test('the camera is a function of the position: the same position gives the same box, in any order of visits', () => {
  const k = [{x: 0, y: 0, width: 1000, height: 500}, {x: 100, y: 50, width: 200, height: 100}, {x: 400, y: 200, width: 100, height: 50}];
  const forward = [0, 0.2, 0.7, 1, 1.5, 1.9, 2].map(p => cameraAt(k, p));
  const back = [2, 1.9, 1.5, 1, 0.7, 0.2, 0].map(p => cameraAt(k, p)).reverse();
  assert.deepEqual(back, forward);
  assert.deepEqual(cameraAt(k, 0.1), k[0], 'the first part of a beat holds its keyframe');
  assert.deepEqual(cameraAt(k, 1), k[1]);
  const mid = cameraAt(k, 0.7);
  assert.ok(mid.width < k[0].width && mid.width > k[1].width, 'between two keyframes the camera is between them');
  assert.deepEqual(cameraAt(k, 2.9), k[2]);
});

test('with reduced motion the camera has only keyframe values', () => {
  const k = [{x: 0, y: 0, width: 1000, height: 500}, {x: 100, y: 50, width: 200, height: 100}];
  for (const p of [0, 0.3, 0.7, 0.99, 1, 1.5]) assert.ok(k.includes(cameraAt(k, p, {reduced: true})), `position ${p}`);
});

test('boundsOf, fitAspect and the viewBox text', () => {
  const box = boundsOf([{x: 0, y: 0, width: 100, height: 40}, {x: 200, y: 100, width: 100, height: 40}], 0.1, 5);
  assert.deepEqual(box, {x: -30, y: -30, width: 360, height: 200});
  const wide = fitAspect(box, 2);
  assert.ok(Math.abs(wide.width / wide.height - 2) < 1e-9 && wide.width >= box.width && wide.height >= box.height);
  assert.equal(viewBoxOf({x: 1.234, y: 2, width: 3, height: 4.5678}), '1.23 2 3 4.57');
  assert.equal(boundsOf([]), null);
});

test('the camera is applied only when it moved by more than the epsilon', () => {
  const a = {x: 0, y: 0, width: 1000, height: 500};
  assert.equal(cameraMoved(a, {...a, x: 0.5}), false);
  assert.equal(cameraMoved(a, {...a, x: 5}), true);
  assert.equal(cameraMoved(null, a), true);
});
