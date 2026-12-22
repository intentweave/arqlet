// Tests of the flowing edges (flow.js, #1108) and of renderSvg's `flow` option: the markup, the speed cap, the dash period, no flow
// under reduced motion, the direction (the points run from source to target).
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync} from 'node:fs';
import {flowAttributes, flowSpeed, dashPeriod, FLOW_CSS, FLOW_SPEED_MAX, FLOW_DASH} from './flow.js';
import {renderSvg} from './svg.js';

test('dash period: pairs add up, an odd list repeats, junk gives zero', () => {
  assert.equal(dashPeriod('6 9'), 15);
  assert.equal(dashPeriod('4,4'), 8);
  assert.equal(dashPeriod('5'), 10);
  assert.equal(dashPeriod('3 2 1'), 12);
  assert.equal(dashPeriod(''), 0);
  assert.equal(dashPeriod('x y'), 0);
});

test('the speed grows with the weight and is capped', () => {
  assert.equal(flowSpeed(1), 24);
  assert.ok(flowSpeed(8) > flowSpeed(2));
  assert.equal(flowSpeed(1e9), FLOW_SPEED_MAX);
  assert.equal(flowSpeed(5, 1000), FLOW_SPEED_MAX);
  assert.equal(flowSpeed(NaN, NaN), 24);
  assert.equal(flowSpeed(-3), 24);
});

test('attributes: class, dash and the duration that makes the wanted speed', () => {
  const a = flowAttributes();
  assert.equal(a.class, 'lw-flow');
  assert.equal(a['stroke-dasharray'], FLOW_DASH);
  assert.match(a.style, /^--lw-flow-duration:0\.625s;--lw-flow-period:15$/);   // 15 units at 24 units per second
  assert.match(flowAttributes({weight: 1e9}).style, /--lw-flow-duration:0\.25s/);   // 15 / 60
  assert.deepEqual(flowAttributes({dash: '0 0'}), {});
});

test('the css moves the pattern by one period per cycle and stops under reduced motion', () => {
  assert.match(FLOW_CSS, /@keyframes lw-flow\{to\{stroke-dashoffset:calc\(-1 \* var\(--lw-flow-period,15\)\)\}\}/);
  assert.match(FLOW_CSS, /@media \(prefers-reduced-motion:reduce\)\{\.lw-flow\{animation:none\}\}/);
});

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const draw = options => {
  const svg = new Element('svg');
  renderSvg(svg, JSON.parse(readFileSync(new URL('fixtures/state-tcp.scene.json', import.meta.url), 'utf8')), {document: {createElementNS: (_, t) => new Element(t)}, ...options});
  return svg;
};
const all = n => [n, ...n.children.flatMap(all)];
const routes = svg => all(svg).filter(n => n.tag === 'polyline' && n.attrs['data-route-id'] && !n.attrs.class?.includes('route-hit'));

test('renderSvg without flow: unchanged, no animation, arrowheads', () => {
  const svg = draw({});
  assert.ok(routes(svg).length > 0);
  assert.ok(routes(svg).every(r => !r.attrs.class?.includes('lw-flow') && r.attrs['marker-end']));
  assert.ok(!all(svg).some(n => n.tag === 'style'));
});

test('renderSvg with flow: every route flows, no arrowhead, the rules are embedded once', () => {
  const svg = draw({flow: true, reducedMotion: false});
  const rs = routes(svg);
  assert.ok(rs.length > 0);
  for (const r of rs) {
    assert.match(r.attrs.class, /lw-flow/);
    assert.equal(r.attrs['stroke-dasharray'], FLOW_DASH);
    assert.match(r.attrs.style, /--lw-flow-duration:/);
    assert.equal(r.attrs['marker-end'], undefined, 'direction by motion, no arrowhead');
  }
  const styles = all(svg).filter(n => n.tag === 'style');
  assert.equal(styles.length, 1);
  assert.equal(styles[0].textContent, FLOW_CSS);
});

test('renderSvg with flow under reduced motion: static dashes, the arrowhead carries the direction, nothing moves', () => {
  const svg = draw({flow: true, reducedMotion: true});
  for (const r of routes(svg)) {
    assert.equal(r.attrs['stroke-dasharray'], FLOW_DASH);
    assert.ok(r.attrs['marker-end'], 'arrowhead kept');
    assert.ok(!r.attrs.class?.includes('lw-flow'), 'no animation class');
  }
  assert.ok(!all(svg).some(n => n.tag === 'style'));
});

test('the speed option and the cap reach the markup; a style dash is kept', () => {
  const fast = routes(draw({flow: {speed: 1e6}, reducedMotion: false}))[0];
  assert.match(fast.attrs.style, /--lw-flow-duration:0\.25s/);
  const dashed = routes(draw({flow: {dash: '3 3'}, reducedMotion: false}))[0];
  assert.equal(dashed.attrs['stroke-dasharray'], '3 3');
  assert.match(dashed.attrs.style, /--lw-flow-period:6/);
});

test('the route points run from the source to the target, the way the dashes move', () => {
  const s = JSON.parse(readFileSync(new URL('fixtures/state-tcp.scene.json', import.meta.url), 'utf8'));
  const svg = draw({flow: true, reducedMotion: false});
  for (const r of routes(svg)) {
    const route = s.routes.find(x => x.id === r.attrs['data-route-id']);
    const first = r.attrs.points.split(' ')[0].split(',').map(Number);
    assert.ok(Math.hypot(first[0] - route.points[0].x, first[1] - route.points[0].y) < 40, 'starts at the source end');
  }
});
