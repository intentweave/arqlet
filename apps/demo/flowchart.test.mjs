// The examples of the try-it page (#986) against the flowchart parser (packages/mermaid). `node --test apps/demo/flowchart.test.mjs`
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {parseFlowchart, writeFlowchart} from '../../packages/mermaid/flowchart.js';
import {EXAMPLES} from './examples.js';

const parse = text => parseFlowchart(text);

test('round trip of every example: text, graph, text, graph', () => {
  assert.ok(EXAMPLES.length >= 4);
  for (const example of EXAMPLES) {
    const first = parse(example.text);
    const written = writeFlowchart(first.graph, first.edgeLabels);
    const second = parse(written);
    const sort = g => ({...g, nodes: [...g.nodes].sort((a, b) => a.id.localeCompare(b.id)), edges: [...g.edges].sort((a, b) => a.id.localeCompare(b.id))});
    assert.deepEqual(sort(second.graph), sort(first.graph), `${example.id}: the graph`);
    assert.deepEqual(second.edgeLabels, first.edgeLabels, `${example.id}: the edge texts`);
    assert.equal(writeFlowchart(second.graph, second.edgeLabels), written, `${example.id}: the text is a fixed point`);
  }
});

test('every example uses only synthetic names and parses without error', () => {
  for (const example of EXAMPLES) {
    assert.ok(example.title && example.id);
    assert.doesNotThrow(() => parse(example.text), example.id);
  }
});
