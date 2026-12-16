const ASPECTS = ['advisor', 'workplace', 'awards', 'works', 'studentOf', 'memberOf', 'influencedBy', 'collaboratedWith'];
export const INPUTS = {
  a4: ['aspects-4-works', 200, 380, 4],
  a8: ['aspects-8-all', 200, 506, 8],
  d500: ['dense-500n-1500e', 500, 1500, 8],
  d1000: ['dense-200n-1000e', 200, 1000, 8],
  d2000: ['dense-200n-2000e', 200, 2000, 8],
};
// Same generator as benchmarks/organic-import.mjs (seed 722).
export function graph(nodes, edges, aspects, seed = 722) {
  let s = seed;
  const next = n => Math.floor(((s = (s * 1103515245 + 12345) % 2147483648) / 2147483648) * n);
  const ns = Array.from({length: nodes}, (_, i) => ({id: `q${i}`, kind: i % 3 === 0 ? 'person' : 'entity', label: `Q${i}`}));
  const es = Array.from({length: edges}, (_, i) => {
    const a = next(nodes);
    const b = next(5) === 0 ? next(nodes) : (a + 1 + next(12)) % nodes;
    return {id: `r${i}`, kind: ASPECTS[i % aspects], source: `q${a}`, target: `q${b === a ? (a + 1) % nodes : b}`};
  });
  return {nodes: ns, edges: es, defaultStrategy: 'organic'};
}
export const inputGraph = key => graph(...INPUTS[key].slice(1));
