// Tests of the pure parts of the force section (force-math.js): the scatter is a fixed sequence, a point is clamped into the area, and a line leaves a box where its edge is.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {sequence, clampInto, clipToBox, STEPS_PER_FRAME, STEPS_PER_CALL} from './force-math.js';

test('the sequence is the same for one seed, differs for another, and stays in [0, 1)', () => {
  const a = sequence(7), b = sequence(7), c = sequence(8);
  const xs = Array.from({length: 50}, () => a()), ys = Array.from({length: 50}, () => b()), zs = Array.from({length: 50}, () => c());
  assert.deepEqual(xs, ys);
  assert.notDeepEqual(xs, zs);
  assert.ok(xs.every(v => v >= 0 && v < 1));
  assert.ok(new Set(xs).size > 45);
});
test('a point is clamped into the area with room for the box', () => {
  const area = {x: 0, y: 0, width: 100, height: 50};
  assert.deepEqual(clampInto({x: -20, y: 70}, area, 10, 5), {x: 10, y: 45});
  assert.deepEqual(clampInto({x: 40, y: 20}, area, 10, 5), {x: 40, y: 20});
});
test('a line is cut at the box it ends at, on the side it comes from', () => {
  const end = clipToBox({x: 0, y: 0}, {x: 100, y: 0}, {w: 20, h: 10}, 0);
  assert.deepEqual(end, {x: 80, y: 0});
  const diagonal = clipToBox({x: 0, y: 0}, {x: 100, y: 100}, {w: 20, h: 10}, 0);
  assert.ok(Math.abs(diagonal.y - 90) < 1e-9 && Math.abs(diagonal.x - 90) < 1e-9);
  // Boxes that overlap: the line has no length, so the centre stays.
  assert.deepEqual(clipToBox({x: 0, y: 0}, {x: 5, y: 0}, {w: 20, h: 10}, 0), {x: 5, y: 0});
});
test('a frame asks for fewer steps than one call allows', () => assert.ok(STEPS_PER_FRAME >= 1 && STEPS_PER_FRAME < STEPS_PER_CALL && STEPS_PER_CALL <= 14));
