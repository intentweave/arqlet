// The scenario of the recovery tests (#250), shared by the in-process tests and the ones against a backend: a graph with
// containers, and the steps of a session (imports, view changes, content, patches, a deferred layout, reads). The steps are
// what a host does; the tests compare what a recovered session answers to what one that was never evicted answered.

// A graph with three containers of six leaves, a chain inside each and edges between them.
export function makeGraph(extra = 0) {
  const nodes = [];
  const edges = [];
  for (let g = 0; g < 3; g++) {
    nodes.push({id: `g${g}`, kind: 'directory', label: `Group ${g}`, parentId: null});
    for (let i = 0; i < 6 + extra; i++) {
      nodes.push({id: `g${g}n${i}`, kind: 'symbol', label: `Node ${g}.${i}`, parentId: `g${g}`});
      if (i) edges.push({id: `g${g}e${i}`, kind: 'calls', source: `g${g}n${i - 1}`, target: `g${g}n${i}`});
    }
  }
  edges.push({id: 'x1', kind: 'calls', source: 'g0n0', target: 'g1n3'}, {id: 'x2', kind: 'calls', source: 'g1n5', target: 'g2n1'},
    {id: 'x3', kind: 'calls', source: 'g2n4', target: 'g0n2'}, {id: 'loop', kind: 'calls', source: 'g1n1', target: 'g1n1'});
  return {nodes, edges};
}

export const json = value => JSON.stringify(value);

// The steps of a scenario: each returns what it observed. The never-evicted session and the evicted one run the same steps.
export const steps = [
  s => s.import(makeGraph(), {limit: 100}),
  s => s.collapse('g1'),
  s => s.payload({set: {nodes: {g0n0: {owner: 'a', n: 1}}, edges: {x1: {w: 3}}}}),
  s => s.patch({nodes: [{id: 'extra', kind: 'symbol', label: 'Extra', parentId: 'g0'}], edges: [{id: 'xe', kind: 'calls', source: 'extra', target: 'g0n1'}]}),
  s => s.expand('g1'),
  s => s.pin('g0n2', {x: 300, y: 40}),
  s => s.layoutMode('onDemand'),
  s => s.patch({changeNodes: [{id: 'g2n2', label: 'Renamed'}]}, {layout: 'defer'}),
  s => s.patch({removeEdges: ['x3']}, {layout: 'defer'}),
  s => s.scene(),
  s => s.toggle('g2'),
  s => s.layoutMode('immediate'),
  s => s.change({patch: {edges: [{id: 'y1', kind: 'calls', source: 'g2n0', target: 'g0n4'}]}, payload: {set: {nodes: {g2n0: {tag: 'y'}}}}}),
  s => s.find('Renamed'),
  s => s.reveal(['g1n4']),
  s => s.details({nodeId: 'g0n0'}),
  s => s.content(),
  s => s.exportSnapshot(),
];

export async function runSteps(session, {evictBefore, evict} = {}) {
  const seen = [];
  for (let i = 0; i < steps.length; i++) {
    if (evictBefore?.includes(i)) evict();
    seen.push(json(await steps[i](session)));
  }
  return seen;
}

