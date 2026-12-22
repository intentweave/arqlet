// Tests of the rounded routes (round.js): ends kept, every curve inside the corner's triangle, no rounding of a straight run.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {roundedPath} from './round.js';

test('a route of two points is a line', () => assert.equal(roundedPath([0, 0, 10, 0], 3), 'M 0 0 L 10 0'));
test('the ends are the route\'s own points and a corner becomes a curve cut at the radius', () => {
  assert.equal(roundedPath([0, 0, 10, 0, 10, 10], 2), 'M 0 0 L 8 0 Q 10 0 10 2 L 10 10');
});
test('the cut is at most half of a short segment, so neighbouring corners never overlap', () => {
  const d = roundedPath([0, 0, 4, 0, 4, 2, 10, 2], 100);
  assert.equal(d, 'M 0 0 L 3 0 Q 4 0 4 1 L 4 1 Q 4 2 5 2 L 10 2');
});
test('a repeated point does not make a curve', () => assert.equal(roundedPath([0, 0, 0, 0, 5, 0], 2), 'M 0 0 L 5 0'));
test('every control point is a vertex of the route', () => {
  const pts = [0, 0, 30, 5, 40, 40, 80, 45];
  const vertices = new Set([1, 2].map(i => `${pts[2 * i]} ${pts[2 * i + 1]}`));
  const controls = [...roundedPath(pts, 6).matchAll(/Q (\S+) (\S+)/g)].map(m => `${m[1]} ${m[2]}`);
  assert.equal(controls.length, 2);
  for (const c of controls) assert.ok(vertices.has(c));
});
