// Leaf shape and colouring of the cluster overview's panel (ADR 0034 sections 14 and 17, provisional): the request fields the panel
// sends, and the drawing data a box-shaped or coloured answer gives. The engine answers are those of the WASM module and of the
// native `layout-command` (browser and backend mode). Expected values come from the graph below, worked out by hand.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {createEngine} from '@arqlet/engine-client/wasm-client.js';
import {overviewModel, overviewBuffers, valueColour, NO_VALUE_COLOUR, SHAPE_STRIDE, LINE_STRIDE} from '@arqlet/viewer/overview.js';
import {layoutOptionsFor, leafShapeRequest, colorByOption, legendOf, partitionOf, partitionText} from './appearance.js';

// A container `c` of `a`, `b`, `d` (kinds fn, fn, method), `e` (method) and a root `o`; parallel edges a to b (two), b to a, a cycle
// through d, a self-loop; the ports of the second step on `a` and `b`.
function graph(ports = false) {
  const node = (id, kind, parentId = null) => ({id, kind, label: id, parentId});
  const edge = (id, source, target) => ({id, kind: 'call', source, target});
  return {
    nodes: [node('c', 'crate'), node('a', 'fn', 'c'), node('b', 'fn', 'c'), node('d', 'method', 'c'), node('e', 'method', 'c'), node('o', 'fn')],
    edges: [edge('e1', 'a', 'b'), edge('e2', 'a', 'b'), edge('e3', 'b', 'a'), edge('e4', 'b', 'd'), edge('e5', 'd', 'a'), edge('e6', 'e', 'e'), edge('e7', 'a', 'o')],
    ...(ports ? {
      ports: [{id: 'pa1', nodeId: 'a', side: 'right', offset: 0.5}, {id: 'pb1', nodeId: 'b', side: 'left', offset: 0.25}],
      edgePorts: [{edgeId: 'e1', sourcePort: 'pa1', targetPort: 'pb1'}],
    } : {}),
  };
}

// Two rings of 20 calls under a crate `c`: ring x all `fn`, ring y 15 `method` and 5 `fn`; with `communities: 30` they are divided.
function rings() {
  const nodes = [{id: 'c', kind: 'crate', label: 'c', parentId: null}], edges = [];
  for (const [ring, kind] of [['x', 'fn'], ['y', 'method']]) {
    for (let i = 0; i < 20; i++) {
      nodes.push({id: `${ring}${i}`, kind: i < 15 ? kind : 'fn', label: `${ring}${i}`, parentId: 'c'});
      edges.push({id: `${ring}-${i}`, kind: 'call', source: `${ring}${i}`, target: `${ring}${(i + 1) % 20}`});
    }
  }
  return {nodes, edges};
}

const wasm = new URL('./generated/arqlet.wasm', import.meta.url);
const native = new URL('../../target/fast/layout-command', import.meta.url);
const modes = [
  existsSync(wasm) && {name: 'browser (WASM)', run: (await createEngine(readFileSync(wasm)))},
  existsSync(native) && {name: 'backend (native command)', run: request => {
    const out = spawnSync(fileURLToPath(native), {input: JSON.stringify(request), encoding: 'utf8', maxBuffer: 1 << 28});
    assert.equal(out.status, 0, out.stderr);
    return JSON.parse(out.stdout);
  }},
].filter(Boolean);
test('some deployment mode is available', () => assert.ok(modes.length > 0));

/** The shapes of a buffer: `[cx, cy, hx, hy, kind]` per shape (six vertices each). */
function shapes(buffer) {
  const out = [];
  for (let v = 0; v < buffer.length; v += 6 * SHAPE_STRIDE) out.push({cx: buffer[v], cy: buffer[v + 1], hx: buffer[v + 2], hy: buffer[v + 3], rgb: [...buffer.slice(v + 6, v + 9)], kind: buffer[v + 10]});
  return out;
}
const near = (a, b) => Math.abs(a - b) < 1e-4;

test('the request fields: boxes drop nodeRadius, discs send nothing, colour choices map to the engine keys', () => {
  const options = {nodeRadius: 4, gap: 2};
  assert.deepEqual(layoutOptionsFor(options, 'disc'), options);
  assert.deepEqual(layoutOptionsFor(options, 'box'), {gap: 2});
  assert.deepEqual(layoutOptionsFor(options, 'ports'), {gap: 2});
  assert.deepEqual(leafShapeRequest('disc'), {});
  assert.deepEqual(leafShapeRequest('box'), {leafShape: 'box'});
  assert.deepEqual(leafShapeRequest('ports'), {leafShape: 'ports'});
  assert.equal(colorByOption(''), null);
  assert.equal(colorByOption('kind'), 'kind');
  assert.equal(colorByOption('top'), 'depth:0');
  assert.equal(colorByOption('top', true), 'dimension:top');
  assert.equal(colorByOption('top', true, 'top-container'), 'dimension:top-container');
  assert.equal(colorByOption('depth:1'), 'depth:1');
  assert.equal(colorByOption('depth:1', true), null, 'a graph without containment has no depth');
});

for (const {name, run} of modes) {
  test(`${name}: a box answer is drawn as boxes of the answer's sizes, merged edges as bands`, async () => {
    const response = await run({op: 'overview', graph: graph(), options: layoutOptionsFor({nodeRadius: 4, communities: 0}, 'box'), ...leafShapeRequest('box')});
    assert.equal(response.ok, true, response.error);
    const o = response.overview, ids = Array.from(o.ids);
    assert.ok(o.boxWidth && o.boxHeight && o.edgeWeight, 'the answer has the boxes and the merged edges');
    const buffers = overviewBuffers(overviewModel(o));
    const boxes = shapes(buffers.discs).filter(s => s.kind === 2);
    const leaves = ids.filter((_, i) => o.boxWidth[i] > 0);
    assert.deepEqual(leaves.sort(), ['a', 'b', 'd', 'e', 'o']);
    assert.equal(boxes.length, leaves.length, 'one rect per leaf');
    for (const id of ['a', 'o']) {
      const i = ids.indexOf(id), box = boxes.find(s => near(s.cx, o.x[i]) && near(s.cy, o.y[i]));
      assert.ok(box, `${id} has its rect`);
      assert.ok(near(box.hx, o.boxWidth[i] / 2) && near(box.hy, o.boxHeight[i] / 2), `${id}: half sizes ${box.hx} ${box.hy} of ${o.boxWidth[i]} by ${o.boxHeight[i]}`);
    }
    // The container stays a disc.
    assert.ok(shapes(buffers.discs).some(s => s.kind !== 2 && near(s.hx, o.r[ids.indexOf('c')])), 'c is a disc');
    // e1 and e2 are one edge of weight 2; that edge is a band (triangles), not a line.
    const merged = Array.from(o.edgeWeight).filter(w => w > 1);
    assert.deepEqual(merged, [2]);
    assert.ok(buffers.count.buses >= 6, 'the merged edge is drawn as a band of triangles');
    assert.equal(buffers.count.edges / 2, o.edges.length / 2 - merged.length, 'the other edges stay lines');
  });

  test(`${name}: a ports answer is drawn with its ports, and its edges end on them`, async () => {
    const response = await run({op: 'overview', graph: graph(true), options: layoutOptionsFor({nodeRadius: 4, communities: 0}, 'ports'), ...leafShapeRequest('ports')});
    assert.equal(response.ok, true, response.error);
    const o = response.overview;
    assert.deepEqual(o.ports.ids.sort(), ['pa1', 'pb1']);
    const drawn = shapes(overviewBuffers(overviewModel(o)).discs).filter(s => s.hx === 2.5 && s.hy === 2.5);
    assert.equal(drawn.length, 2, 'one small box per port');
    for (let k = 0; k < o.ports.x.length; k++) assert.ok(drawn.some(s => near(s.cx, o.ports.x[k]) && near(s.cy, o.ports.y[k])));
  });

  test(`${name}: colorBy gives one colour per value, a legend and the purity of each cluster`, async () => {
    const g = rings();
    const response = await run({op: 'overview', graph: g, options: {communities: 30, colorBy: colorByOption('kind')}});
    assert.equal(response.ok, true, response.error);
    const o = response.overview, ids = Array.from(o.ids);
    const kindOf = new Map(g.nodes.map(n => [n.id, n.kind]));
    // Values in byte order of what the graph has: crate (c), fn, method.
    assert.deepEqual(o.colors.values, ['crate', 'fn', 'method']);
    const legend = legendOf(o);
    assert.deepEqual(legend.map(e => e.value), ['crate', 'fn', 'method']);
    assert.equal(new Set(legend.map(e => e.colour.join())).size, 3, 'a colour per value');
    assert.deepEqual(legend.map(e => e.nodes).reduce((a, b) => a + b), ids.length, 'every node has a value here');
    // Each community's purity, worked out from the graph: the share of its most common kind among the leaves below it.
    const below = i => ids.filter((id, k) => kindOf.has(id) && k !== i && (() => { for (let p = o.parent[k]; p >= 0; p = o.parent[p]) if (p === i) return true; return false; })());
    const communities = ids.map((id, i) => [id, i]).filter(([id]) => id.startsWith('community:'));
    assert.ok(communities.length >= 2, 'the rings are divided');
    for (const [id, i] of communities) {
      const counts = new Map();
      for (const leaf of below(i)) counts.set(kindOf.get(leaf), (counts.get(kindOf.get(leaf)) ?? 0) + 1);
      const [value, count] = [...counts].sort((x, y) => y[1] - x[1] || (x[0] < y[0] ? -1 : 1))[0];
      const total = [...counts.values()].reduce((a, b) => a + b);
      const part = partitionOf(o, i);
      assert.equal(part.value, value, id);
      assert.ok(near(part.share, Math.round(count / total * 100) / 100), `${id}: ${part.share} of ${count}/${total}`);
      assert.equal(partitionText(o, i), `kind: ${value} (${Math.round(count / total * 100)} % pure)`);
    }
    assert.equal(partitionOf(o, ids.indexOf('x0')), null, 'a leaf has no purity');
    // The drawing: every leaf's shape has the colour of its value.
    const drawn = shapes(overviewBuffers(overviewModel(o)).discs).filter(s => s.kind === 0);
    for (const id of ['x0', 'y0', 'y19']) {
      const i = ids.indexOf(id), shape = drawn.find(s => near(s.cx, o.x[i]) && near(s.cy, o.y[i]));
      assert.ok(shape, id);
      assert.ok(shape.rgb.every((v, k) => near(v, valueColour(o.colors.color[i])[k])), `${id} is coloured by ${o.colors.values[o.colors.color[i]]}`);
    }
    assert.ok(!drawn.some(s => s.rgb.every((v, k) => near(v, NO_VALUE_COLOUR[k]))), 'every node has a value here');
    // Two kinds of leaf, two colours.
    assert.notDeepEqual(drawn.find(s => near(s.cx, o.x[ids.indexOf('x0')])).rgb, drawn.find(s => near(s.cx, o.x[ids.indexOf('y0')])).rgb);
  });

  test(`${name}: without colorBy the answer has no colours, and the drawing is the cluster colours`, async () => {
    const response = await run({op: 'overview', graph: graph(), options: {communities: 0}});
    assert.equal(response.ok, true, response.error);
    assert.equal(response.overview.colors, undefined);
    assert.equal(legendOf(response.overview), null);
  });
}

test('the line stride is the buffer layout the drawing test reads', () => assert.equal(LINE_STRIDE, 6));
