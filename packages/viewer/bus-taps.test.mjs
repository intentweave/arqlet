// #883: a tap that carries several edges is one drawn polyline that lights up when any of its edges is on the trace.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
  getAttribute(k) { return this.attrs[k] ?? null; }
  querySelector() { return null; }
  querySelectorAll(selector) {
    const [tag, attr] = selector.match(/^(\w*)\[([\w-]+)\]$/)?.slice(1) ?? [];
    if (!attr) return [];
    return all(this).filter(e => e !== this && (!tag || e.tag === tag) && attr in e.attrs);
  }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const all = (el, out = []) => { out.push(el); el.children.forEach(c => all(c, out)); return out; };
const base = () => JSON.parse(readFileSync(new URL('fixtures/state-tcp.scene.json', import.meta.url), 'utf8'));
const withBus = () => {
  const s = base();
  const node = s.nodes.find(n => !n.container).id;
  s.busLines = [{id: 'bus', label: 'bus', kind: 'bus', bounds: {x: 0, y: -60, width: 200, height: 6}, taps: [
    {edge: 'in0', node, points: [{x: 10, y: -20}, {x: 10, y: -54}], edges: [{id: 'in0', toBus: true, kind: 'c'}, {id: 'recv', toBus: false, kind: 'c'}]},
  ]}];
  return s;
};
const tapLine = svg => all(svg).find(e => e.tag === 'polyline' && e.attrs['data-route-ids']?.split(' ').includes('in0'));

test('the drawn tap names every edge it stands for', () => {
  const svg = new Element('svg');
  renderSvg(svg, withBus(), {document});
  assert.equal(tapLine(svg).attrs['data-route-ids'], 'in0 recv');
  assert.equal(tapLine(svg).attrs['data-route-id'], 'in0', 'the first edge stays the one id');
});

test('a trace through the second edge of a tap lights the drawn tap, one through neither leaves it receding', () => {
  const lit = new Element('svg');
  renderSvg(lit, withBus(), {document, trace: {nodes: [], routes: ['recv']}});
  assert.equal(tapLine(lit).attrs['stroke-opacity'], '1');
  const other = new Element('svg');
  renderSvg(other, withBus(), {document, trace: {nodes: [], routes: ['elsewhere']}});
  assert.notEqual(other.children.length && tapLine(other).attrs['stroke-opacity'], '1');
});
