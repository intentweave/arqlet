// The page's style sheet carries the flow rules of the viewer (#1108): the content security policy has no inline style element, so demo.css repeats them.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync} from 'node:fs';
import {FLOW_CSS} from '../../packages/viewer/flow.js';

test('demo.css holds the flow rules of packages/viewer/flow.js', () => {
  assert.ok(readFileSync(new URL('demo.css', import.meta.url), 'utf8').includes(FLOW_CSS));
});
test('the overview drawing uses the bundling and the flow', () => {
  const views = readFileSync(new URL('views.js', import.meta.url), 'utf8');
  for (const word of ['bundleEdges', 'flowAttributes', "edgeStyle === 'bundled'"]) assert.ok(views.includes(word), word);
});
