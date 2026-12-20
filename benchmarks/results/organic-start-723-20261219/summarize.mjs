// node summarize.mjs rows.jsonl: the table of the measurement (one line per view, then totals and medians).
import {readFileSync} from 'node:fs';
const rows = readFileSync(process.argv[2], 'utf8').trim().split('\n').map(l => JSON.parse(l));
const ok = rows.filter(r => !r.error), bad = rows.filter(r => r.error);
const f = (r, k) => r.warm[k] / Math.max(r.fresh[k], 1e-9);
const med = v => v.slice().sort((a, b) => a - b)[v.length >> 1];
const sum = (m, k) => ok.reduce((a, r) => a + r[m][k], 0);
console.log('view  nodes | kept share fresh/warm | median disp fresh/warm | max warm | order fresh/warm | instr warm/fresh');
for (const r of ok) console.log(`${r.view} ${r.nodes} | ${(r.fresh.kept / r.fresh.of).toFixed(2)}/${(r.warm.kept / r.warm.of).toFixed(2)} | ${r.fresh.median}/${r.warm.median} | ${r.warm.max} | ${r.fresh.order}/${r.warm.order} | ${(r.warm.instr / r.fresh.instr).toFixed(2)}`);
const natively = r => /^(imp-|org-|ds-organic-)/.test(r.view);
console.log(`\nviews: ${ok.length} measured, ${bad.length} errors ${bad.map(r => r.view + ': ' + r.error).join('; ')}`);
for (const [label, set] of [['organic views (imp-*, org-*, ds-organic-*)', ok.filter(natively)], ['other datasets as they are (layered, tree, bus areas; start is not meant for them)', ok.filter(r => !natively(r))]]) {
  const sum = (m, k) => set.reduce((a, r) => a + r[m][k], 0);
  console.log(`\n== ${label}: ${set.length} views`);
  console.log(`median kept share (within 1 unit): fresh ${med(set.map(r => r.fresh.kept / r.fresh.of)).toFixed(3)}, warm ${med(set.map(r => r.warm.kept / r.warm.of)).toFixed(3)}`);
  console.log(`views with at least 90 % kept: fresh ${set.filter(r => r.fresh.kept / r.fresh.of >= .9).length}, warm ${set.filter(r => r.warm.kept / r.warm.of >= .9).length}`);
  console.log(`median displacement (share of extent): fresh ${med(set.map(r => r.fresh.median))}, warm ${med(set.map(r => r.warm.median))}; median of max warm ${med(set.map(r => r.warm.max))}`);
  console.log(`median order kept: fresh ${med(set.map(r => r.fresh.order))}, warm ${med(set.map(r => r.warm.order))}`);
  console.log(`median instructions warm/fresh ${med(set.map(r => r.warm.instr / r.fresh.instr)).toFixed(2)}; total warm ${(sum('warm', 'instr') / 1e9).toFixed(1)}e9, fresh ${(sum('fresh', 'instr') / 1e9).toFixed(1)}e9; views warm cheaper ${set.filter(r => r.warm.instr < r.fresh.instr).length}`);
  for (const k of ['overlaps', 'hits', 'crossings', 'bends', 'area', 'geom']) console.log(`total ${k}: fresh ${sum('fresh', k)}, warm ${sum('warm', k)}; views warm worse: ${set.filter(r => r.warm[k] > r.fresh[k]).length}, better: ${set.filter(r => r.warm[k] < r.fresh[k]).length}`);
  console.log(`incomplete drawings (drawn != edges): fresh ${set.filter(r => r.fresh.drawn !== r.fresh.edges).length}, warm ${set.filter(r => r.warm.drawn !== r.warm.edges).length}`);
}
