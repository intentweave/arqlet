// Provisional (#1151): labels at the ends of an edge arrive in `scene.labels` (kind `end`, id `<edge>#source` or `#target`) and
// are drawn like any label, by renderSvg and by the GPU buffers.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {renderSvg} from './svg.js';
import {sceneBuffers} from './scene-buffers.js';

class El { constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.text = ''; } append(...c) { this.children.push(...c); } replaceChildren() { this.children = []; } setAttribute(k, v) { this.attrs[k] = v; } set textContent(t) { this.text = t; } }
const walk = (e, f) => { f(e); for (const c of e.children ?? []) walk(c, f); };
const box = (id, x) => ({id, kind: 'leaf', label: id, parentId: null, bounds: {x, y: 40, width: 60, height: 40}, container: false});
const scene = () => ({
  schemaVersion: 1, revision: 1, layoutVersion: 1, bounds: {x: 0, y: 0, width: 400, height: 120}, showPorts: false,
  nodes: [box('a', 20), box('b', 300)],
  routes: [{id: 'a->b', source: 'a', target: 'b', points: [{x: 80, y: 60}, {x: 300, y: 60}], weight: 1}],
  ports: [], crossings: [],
  labels: [
    {id: 'a->b#source', kind: 'end', text: 'owner\n1', bounds: {x: 90, y: 30, width: 40, height: 28}},
    {id: 'a->b#target', kind: 'end', text: 'items\n1..*', bounds: {x: 250, y: 30, width: 40, height: 28}},
  ],
});

test('end labels are drawn by renderSvg and by the GPU buffers, one text per line', () => {
  const host = new El('svg');
  renderSvg(host, scene(), {document: {createElementNS: (_, t) => new El(t)}});
  const ids = [];
  walk(host, e => { if (e.tag === 'rect' && e.attrs['data-label-id']) ids.push(e.attrs['data-label-id']); });
  assert.deepEqual(ids, ['a->b#source', 'a->b#target']);
  const lines = [];
  walk(host, e => { if (e.tag === 'tspan') lines.push(e.text); });
  assert.deepEqual(lines, ['owner', '1', 'items', '1..*']);
  const b = sceneBuffers(scene());
  assert.deepEqual(b.texts.filter(t => /^(owner|1|items|1\.\.\*)$/.test(t.text)).map(t => t.text), ['owner', '1', 'items', '1..*']);
});
