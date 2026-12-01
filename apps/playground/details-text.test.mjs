import {test} from 'node:test';
import assert from 'node:assert/strict';
import {describeDetails, detailsLine} from './details-text.js';

test('details text: loading, full and error states', () => {
  const node = properties => ({label: 'Beta', kind: 'fn', parents: ['pkg'], properties});
  assert.equal(describeDetails(null), null);
  assert.equal(detailsLine({ok: true, properties: 'loading', node: node({})}), 'Beta (fn) · in pkg · loading properties …');
  const full = describeDetails({ok: true, node: {...node({description: 'second', owner: 'Ann', loc: 5}), incoming: 1, outgoing: 2}});
  assert.equal(full.state, null);
  assert.equal(full.description, 'second');
  assert.deepEqual(full.properties, [['owner', 'Ann'], ['loc', '5']]);
  assert.match(detailsLine({ok: true, properties: 'error', propertiesError: 'down', node: node({})}), /properties failed: down$/);
  assert.equal(detailsLine({ok: true, edge: {source: 'a', target: 'b', properties: {description: 'calls'}}}), 'edge a → b · calls');
});
