// #713: a leaf label is cut by the width of its box (and a font metric the caller may give), not at a fixed count.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {renderSvg} from './svg.js';

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const find = (e, pred, out = []) => { if (pred(e)) out.push(e); for (const c of e.children ?? []) find(c, pred, out); return out; };

// One leaf of the given label and box width, drawn with the options.
function leafText(label, width, options = {}) {
  const scene = JSON.parse(readFileSync(new URL('fixtures/state-tcp.scene.json', import.meta.url), 'utf8'));
  const node = scene.nodes[0];
  node.label = label;
  node.bounds.width = width;
  const svg = new Element('svg');
  renderSvg(svg, scene, {document, ...options});
  const g = find(svg, e => e.tag === 'g' && e.attrs['data-node-id'] === node.id)[0];
  const text = g.children.find(e => e.tag === 'text');
  return {text, g};
}
const titleOf = e => e.children.find(c => c.tag === 'title')?.textContent;

const LONG = 'Nobel Prize in Physics for the discovery of something remarkable in 1999';

test('a wide box shows the whole label', () => {
  const {text} = leafText(LONG, 700);
  assert.equal(text.textContent, LONG);
});

test('a label that does not fit is cut with an ellipsis at the box width, the full label in a title', () => {
  const {text, g} = leafText(LONG, 300);
  assert.ok(text.textContent.endsWith('…'));
  assert.ok(text.textContent.length < LONG.length && text.textContent.length > 23);
  assert.ok(LONG.startsWith(text.textContent.slice(0, -1)));
  assert.equal(titleOf(text), LONG);
  assert.equal(g.attrs['aria-label'], LONG);
});

test('the default box (180) keeps the old cut position and a label that fits is unchanged', () => {
  assert.equal(leafText('x'.repeat(23), 180).text.textContent, 'x'.repeat(23));
  assert.equal(titleOf(leafText('x'.repeat(23), 180).text), undefined);
  assert.equal(leafText('x'.repeat(40), 180).text.textContent, 'x'.repeat(22) + '…');
});

test('a caller metric decides what fits', () => {
  const narrow = leafText('x'.repeat(40), 180, {labelWidth: () => 1});
  assert.equal(narrow.text.textContent, 'x'.repeat(40));
  const wide = leafText('abcdef', 180, {labelWidth: t => 100 * Array.from(t).length});
  assert.equal(wide.text.textContent, '…');
});
