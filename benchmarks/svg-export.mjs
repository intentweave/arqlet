// Usage: node benchmarks/svg-export.mjs [ELEMENTS ...] (default 10000 100000); #295, provisional.
// Times `sceneToSvg` (packages/viewer/svg-export.js) on a synthetic scene of a grid: ELEMENTS = nodes + routes (one route from each node to
// the next one, so a route per node, two thirds of them bent), no containers, labels inside the boxes. Prints one JSON line per size:
// the median of 5 runs after one warm-up, the size of the string and its sha256 (same input, same bytes). Deterministic input, no seed.
import {createHash} from 'node:crypto';
import {sceneToSvg} from '../packages/viewer/svg-export.js';

function grid(elements) {
  const n = Math.floor(elements / 2), cols = Math.ceil(Math.sqrt(n * 2)), nodes = [], routes = [];
  for (let i = 0; i < n; i++) {
    const x = (i % cols) * 240, y = Math.floor(i / cols) * 100;
    nodes.push({id: `n${i}`, label: `Node ${i}`, kind: 'service', container: false, collapsed: false, invalid: false, aggregate: false, parentId: null, bounds: {x, y, width: 180, height: 54}});
  }
  for (let i = 0; i + 1 < n; i++) {
    const a = nodes[i].bounds, b = nodes[i + 1].bounds;
    const points = b.y === a.y ? [{x: a.x + 180, y: a.y + 27}, {x: b.x, y: b.y + 27}]
      : [{x: a.x + 90, y: a.y + 54}, {x: a.x + 90, y: a.y + 77}, {x: b.x + 90, y: a.y + 77}, {x: b.x + 90, y: b.y}];
    routes.push({id: `e${i}`, source: `n${i}`, target: `n${i + 1}`, invalid: false, weight: 1, kind: 'calls', points});
  }
  const rows = Math.ceil(n / cols);
  return {schemaVersion: 1, revision: 0, layoutVersion: 1, bounds: {x: -30, y: -30, width: cols * 240 + 60, height: rows * 100 + 60}, nodes, routes, labels: [], crossings: [], ports: [], showPorts: false};
}

const sizes = process.argv.slice(2).map(Number);
for (const elements of sizes.length ? sizes : [10000, 100000]) {
  const scene = grid(elements), times = [];
  let svg = sceneToSvg(scene);
  for (let i = 0; i < 5; i++) { const t = process.hrtime.bigint(); svg = sceneToSvg(scene); times.push(Number(process.hrtime.bigint() - t) / 1e6); }
  times.sort((a, b) => a - b);
  console.log(JSON.stringify({elements: scene.nodes.length + scene.routes.length, nodes: scene.nodes.length, routes: scene.routes.length, medianMs: Math.round(times[2]), minMs: Math.round(times[0]), maxMs: Math.round(times[4]), bytes: svg.length, bytesPerElement: Math.round(svg.length / (scene.nodes.length + scene.routes.length)), sha256: createHash('sha256').update(svg).digest('hex').slice(0, 16), heapMB: Math.round(process.memoryUsage().heapUsed / 1e6)}));
}
