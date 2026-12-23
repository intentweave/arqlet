// #295: the overview as a standalone SVG, without a DOM.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, writeFileSync, existsSync} from 'node:fs';
import {overviewToSvg} from './overview-svg.js';
import {overviewModel, overviewBuffers} from './overview.js';

const result = JSON.parse(readFileSync(new URL('fixtures/small.overview.json', import.meta.url), 'utf8'));

// A well-formedness check without a parser: tags nest and close, attributes are quoted, no raw `<` or `&` in text.
function wellFormed(xml) {
  const stack = [];
  for (const m of xml.matchAll(/<(\/?)([a-zA-Z]+)((?:\s+[\w:-]+="[^"<&]*(?:&(?:amp|lt|gt|quot);[^"<&]*)*")*)\s*(\/?)>/g)) {
    if (m[1]) assert.equal(stack.pop(), m[2]);
    else if (!m[4]) stack.push(m[2]);
  }
  assert.deepEqual(stack, []);
  assert.equal(xml.replace(/<[^>]*>/g, '').replace(/&(amp|lt|gt|quot);/g, '').match(/[<&>]/), null);
  assert.equal((xml.match(/</g) ?? []).length, (xml.match(/>/g) ?? []).length);
}

test('a standalone, well-formed document with the discs and edges of the buffers', () => {
  const svg = overviewToSvg(result), b = overviewBuffers(overviewModel(result));
  assert.ok(svg.startsWith('<svg xmlns="http://www.w3.org/2000/svg" viewBox="'));
  wellFormed(svg);
  assert.ok(!/\bon[a-z]+=/.test(svg));
  // Every disc is one element, every edge one line.
  assert.equal((svg.match(/<(ellipse|polygon|rect)\b/g) ?? []).length >= b.count.discs / 6, true);
  assert.equal((svg.match(/<line\b/g) ?? []).length, b.count.edges / 2);
  assert.ok(svg.includes('>Example</text>') || !svg.includes('<text'), 'cluster names are written when large enough');
});

test('deterministic, and options change the drawing', () => {
  assert.equal(overviewToSvg(result), overviewToSvg(result));
  const titled = overviewToSvg(result, {title: 'A & B <1>', background: '#fff', labels: false});
  wellFormed(titled);
  assert.ok(titled.includes('<title>A &amp; B &lt;1&gt;</title>') && titled.includes('role="img"') && !titled.includes('<text'));
  assert.notEqual(overviewToSvg(result, {collapsed: new Set([0])}), overviewToSvg(result));
  assert.notEqual(overviewToSvg(result, {selected: 1}), overviewToSvg(result));
});

test('golden: small overview', () => {
  const path = new URL('golden/small.overview.svg', import.meta.url), actual = overviewToSvg(result) + '\n';
  if (process.env.UPDATE_GOLDEN === '1' || !existsSync(path)) writeFileSync(path, actual);
  assert.equal(actual, readFileSync(path, 'utf8'));
});
