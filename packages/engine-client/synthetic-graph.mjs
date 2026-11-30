// Test helper (#319): a deterministic hierarchical graph of `n` nodes (a quaternary containment tree, ten container kinds),
// about 2.2 edges per node, and a payload of ten scalar properties per node (about 800 bytes of JSON).
export function syntheticGraph(n, seed = 7) {
  let s = seed;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const kinds = ['org', 'site', 'area', 'zone', 'cluster', 'unit', 'module', 'block', 'pack', 'cell'];
  const pad = 'x'.repeat(60);
  const nodes = [];
  const props = {};
  for (let i = 0; i < n; i++) {
    const container = i < n / 20;
    nodes.push({
      id: `n${i}`, kind: container ? kinds[Math.min(9, Math.floor(Math.log2(i + 1) / 2))] : 'leaf', label: `Node ${i}`,
      ...(i > 0 ? {parentId: `n${Math.floor((i - 1) / 4)}`} : {}),
    });
    const p = {};
    for (let k = 0; k < 10; k++) p[`prop${k}`] = k % 2 ? `${pad}${i}` : i * k;
    props[`n${i}`] = p;
  }
  const edges = Array.from({length: Math.round(n * 2.2)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {graph: {nodes, edges}, payload: {nodes: props}};
}
