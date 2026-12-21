// Tests of the link of the try-it page (#986). `node --test apps/demo/share.test.mjs`
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {encodeState, decodeState} from './share.js';
import {EXAMPLES} from './examples.js';

test('a state survives the fragment: text, options, collapsed containers', () => {
  for (const example of EXAMPLES) {
    const state = {mode: 'text', source: example.text, strategy: example.strategy, direction: 'lr', collapsed: ['front']};
    const fragment = encodeState(state);
    assert.match(fragment, /^v1=[A-Za-z0-9_-]+$/, 'only characters a fragment keeps as they are');
    assert.deepEqual(decodeState(`#${fragment}`), state);
  }
});

test('defaults are left out and come back', () => {
  const state = {mode: 'json', source: '{"graph":{"nodes":[],"edges":[]}}', strategy: 'layered', direction: null, collapsed: []};
  assert.deepEqual(decodeState(encodeState(state)), state);
  assert.ok(!atob(encodeState(state).slice(3).replace(/-/g, '+').replace(/_/g, '/') + '==').includes('"s"'));
});

test('the Cypher tab is a mode of the link (#988)', () => {
  const state = {mode: 'cypher', source: 'CREATE (a)-[:T]->(b)', strategy: 'organic', direction: null, collapsed: []};
  assert.deepEqual(decodeState(encodeState(state)), state);
});

test('non-ASCII text and a long text', () => {
  const source = `flowchart LR\nA["Grüße, 世界 ✓"] --> B\n${'C --> D\n'.repeat(20000)}`;
  const back = decodeState(encodeState({mode: 'text', source, strategy: 'layered', direction: null, collapsed: []}));
  assert.equal(back.source, source);
});

test('no fragment is no state; a foreign or damaged one is an error, never a guess', () => {
  assert.equal(decodeState(''), null);
  assert.equal(decodeState('#'), null);
  assert.equal(decodeState(undefined), null);
  assert.match(decodeState('#section-2').error, /not one this page made/);
  assert.match(decodeState('#v1=%%%').error, /damaged/);
  assert.match(decodeState('#v1=eyJ4Ijo1fQ').error, /damaged/);
  const wrongStrategy = 'v1=' + btoa(JSON.stringify({m: 't', x: 'a', s: 'zigzag'})).replace(/=+$/, '');
  assert.match(decodeState(wrongStrategy).error, /damaged/);
});

test('the link says nothing in clear text and goes nowhere: it is a fragment', () => {
  const fragment = encodeState({mode: 'text', source: 'flowchart TB\nA --> B', strategy: 'layered', direction: null, collapsed: []});
  assert.ok(!fragment.includes('flowchart'));
  assert.ok(!fragment.includes('?'));
});
