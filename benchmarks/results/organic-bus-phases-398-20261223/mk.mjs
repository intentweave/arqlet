// node mk.mjs OUTDIR : synthetic organic imports (generator of benchmarks/organic-import.mjs, seed 722, 8 aspects), timings on.
import {writeFileSync, mkdirSync} from 'node:fs';
const out = process.argv[2];
const ASPECTS = ['advisor', 'workplace', 'awards', 'works', 'studentOf', 'memberOf', 'influencedBy', 'collaboratedWith'];
function graph(nodes, edges, seed = 722) {
  let s = seed;
  const next = n => Math.floor(((s = (s * 1103515245 + 12345) % 2147483648) / 2147483648) * n);
  const ns = Array.from({length: nodes}, (_, i) => ({id: `q${i}`, kind: i % 3 === 0 ? 'person' : 'entity', label: `Q${i}`}));
  const es = Array.from({length: edges}, (_, i) => {
    const x = next(nodes);
    const b = next(5) === 0 ? next(nodes) : (x + 1 + next(12)) % nodes;
    return {id: `r${i}`, kind: ASPECTS[i % 8], source: `q${x}`, target: `q${b === x ? (x + 1) % nodes : b}`};
  });
  return {nodes: ns, edges: es, defaultStrategy: 'organic'};
}
mkdirSync(out, {recursive: true});
for (const [n, e] of [[200, 200], [200, 380], [200, 1000], [200, 2000], [500, 1500], [1000, 1000], [1000, 5000], [2000, 6000]])
  writeFileSync(`${out}/syn-n${n}-e${e}.json`, JSON.stringify({op: 'import', graph: graph(n, e), scene: false, timings: true, limit: n}));
