// node run.mjs LIB KEY  -> {lib, key, layoutMs, positions: {id:[cx,cy]}} on stdout. Default settings of each library; the
// tick or iteration counts are the ones named in the record. Node sizes 180 x 54 are given only where a library has the notion.
import {inputGraph} from './gen.mjs';
import {createRequire} from 'node:module';
const require = createRequire(import.meta.url);
const [lib, key] = process.argv.slice(2);
const g = inputGraph(key);
const W = 180, H = 54;
const edges = g.edges.filter(e => e.source !== e.target);
let seed = 42;
Math.random = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 4294967296);
const out = {};
let ms = 0;
const timed = f => { const t = performance.now(); const r = f(); ms = performance.now() - t; return r; };

if (lib === 'd3-default' || lib === 'd3-sized') {
  const {forceSimulation, forceLink, forceManyBody, forceCenter, forceCollide} = await import('d3-force');
  const nodes = g.nodes.map(n => ({id: n.id}));
  const links = edges.map(e => ({source: e.source, target: e.target}));
  timed(() => {
    const sim = forceSimulation(nodes).randomSource(() => Math.random()).force('link', forceLink(links).id(n => n.id)).force('charge', forceManyBody()).force('center', forceCenter(0, 0)).stop();
    if (lib === 'd3-sized') {
      // The settings of benchmarks/eval/organic.mjs (compare.mjs --flat-force).
      sim.force('link', forceLink(links).id(n => n.id).distance(200).strength(0.15)).force('charge', forceManyBody().strength(-900))
        .force('collide', forceCollide(Math.hypot(W, H) / 2 + 12).iterations(2));
    }
    sim.tick(300);
  });
  for (const n of nodes) out[n.id] = [n.x, n.y];
} else if (lib.startsWith('forcegraph')) {
  // force-graph (vasturiano) lays out with d3-force-3d: link, charge, center with their defaults, alphaMin 0, alphaDecay 0.0228,
  // velocityDecay 0.4, numDimensions 2 for the 2D component, ticks as long as the cooldown (15 s, one tick per frame).
  const d3 = await import('d3-force-3d');
  const ticks = Number(lib.split('-')[1] ?? 300);
  const nodes = g.nodes.map(n => ({id: n.id}));
  const links = edges.map(e => ({source: e.source, target: e.target}));
  timed(() => {
    const sim = d3.forceSimulation().numDimensions(2).alphaMin(0).alphaDecay(0.0228).velocityDecay(0.4).randomSource(() => Math.random())
      .force('link', d3.forceLink()).force('charge', d3.forceManyBody()).force('center', d3.forceCenter()).stop();
    sim.nodes(nodes); sim.force('link').id(n => n.id).links(links);
    for (let i = 0; i < ticks; i++) sim.tick();
  });
  for (const n of nodes) out[n.id] = [n.x, n.y];
} else if (lib === 'cose' || lib === 'fcose' || lib === 'cola') {
  const cytoscape = require('cytoscape');
  if (lib === 'fcose') cytoscape.use(require('cytoscape-fcose'));
  if (lib === 'cola') cytoscape.use(require('cytoscape-cola'));
  const cy = cytoscape({headless: true, styleEnabled: true,
    elements: [...g.nodes.map(n => ({data: {id: n.id}})), ...edges.map(e => ({data: {id: e.id, source: e.source, target: e.target}}))],
    style: [{selector: 'node', style: {width: W, height: H}}]});
  const options = {name: lib, animate: false, fit: false};
  timed(() => cy.layout(options).run());
  if (lib === 'cola') await new Promise(r => setTimeout(r, 0));
  for (const n of cy.nodes()) out[n.id()] = [n.position().x, n.position().y];
} else if (lib.startsWith('fa2')) {
  // graphology-layout-forceatlas2 with inferSettings (what its README recommends), 100 iterations (the README's example), starting
  // from random positions as sigma's examples do; fa2-noverlap adds graphology-layout-noverlap afterwards on circles of radius 90.
  const Graph = require('graphology');
  const fa2 = require('graphology-layout-forceatlas2');
  const noverlap = require('graphology-layout-noverlap');
  const [, iterations = '100', after] = lib.split('-');
  const graph = new Graph({type: 'undirected', multi: true});
  for (const n of g.nodes) graph.addNode(n.id, {x: Math.random() * 1000, y: Math.random() * 1000, size: 90});
  for (const e of edges) graph.addEdge(e.source, e.target);
  timed(() => {
    fa2.assign(graph, {iterations: Number(iterations), settings: fa2.inferSettings(graph)});
    if (after === 'noverlap') noverlap.assign(graph);
  });
  graph.forEachNode((id, a) => { out[id] = [a.x, a.y]; });
} else throw new Error(`unknown ${lib}`);
process.stdout.write(JSON.stringify({lib, key, layoutMs: +ms.toFixed(1), positions: out}));
process.exit(0);
