// Tests of the transition position (glide.js): at rest it is null, inside the window of a beat it is a function of the position only,
// the end of a pair is held until the beat settles, and with reduced motion there is no value between the two scenes.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {glideAt, glidePairs, HOLD} from './glide.js';

const opt = {last: 2};
test('at rest: no transition inside the hold of a beat, and on the last beat', () => {
  assert.equal(glideAt(0.2, 0, opt), null);
  assert.equal(glideAt(0.5, 0, opt), null, 'the middle of a beat, where its caption is read, is at rest');
  assert.equal(glideAt(0 + HOLD, 0, opt), null);
  assert.equal(glideAt(2.5, 2, opt), null);
});
test('t runs from 0 to 1 over the rest of the beat, monotone, and is a function of the position', () => {
  let was = 0;
  for (let p = 0.65; p < 1; p += 0.05) {
    const g = glideAt(p, 0, opt);
    assert.ok(g && g.from === 0 && g.to === 1 && g.t > 0 && g.t < 1, `at ${p}`);
    assert.ok(g.t >= was); was = g.t;
    assert.deepEqual(glideAt(p, 0, opt), g);
  }
});
test('scrolling back plays the same values in reverse: the settled beat is the later one', () => {
  for (const p of [0.65, 0.8, 0.9]) assert.equal(glideAt(p, 1, opt).t, glideAt(p, 0, opt).t);
  assert.equal(glideAt(0.2, 1, opt).t, 0, 'before the window the earlier scene, until the beat settles');
});
test('the end of a pair is held after the position has crossed into the next beat, until it settles', () => {
  assert.deepEqual(glideAt(1.05, 0, opt), {from: 0, to: 1, t: 1});
  assert.equal(glideAt(1.05, 1, opt), null);
  assert.deepEqual(glideAt(0.95, 2, opt), {from: 1, to: 2, t: 0});
});
test('reduced motion: never a transition', () => {
  for (const p of [0, 0.65, 0.7, 1.2, 1.9]) for (const s of [0, 1, 2]) assert.equal(glideAt(p, s, {...opt, reduced: true}), null);
});
test('pairs: scenes that differ, not a switch, not overviews', () => {
  const b = (show, extra = {}) => ({show, ...extra});
  assert.deepEqual(glidePairs([b({scene: 1}), b({scene: 3}), b({scene: 3, refused: 4})]), [0]);
  assert.deepEqual(glidePairs([b({overview: 0}), b({overview: 1})]), []);
  assert.deepEqual(glidePairs([b({scope: 0}), b({scope: 1})]), [0]);
  assert.deepEqual(glidePairs([b({scene: 1}), b({scene: 1, highlight: 2})]), []);
});
