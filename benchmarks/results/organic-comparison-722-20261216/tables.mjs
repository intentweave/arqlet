import {readFileSync, readdirSync} from 'node:fs';
const rows = readFileSync('sweep.log', 'utf8').trim().split('\n').map(l => JSON.parse(l));
const keys = ['a4', 'a8', 'd500', 'd1000', 'd2000'];
const libs = ['d3-default', 'd3-sized', 'forcegraph-300', 'forcegraph-900', 'cose', 'fcose', 'cola', 'fa2-100', 'fa2-100-noverlap'];
const num = s => Number(String(s).replace(',', '.'));
console.log('--- libs: layout ms rep1/rep2, instr (rep1)');
for (const lib of libs) {
  const cells = keys.map(k => {
    const r = rows.filter(x => x.key === k && x.lib === lib);
    return `${Math.round(num(r[0].layoutMs))}/${Math.round(num(r[1].layoutMs))} ms, ${(r[0].instructions / 1e9).toFixed(1)}e9`;
  });
  console.log('|', lib, '|', cells.join(' | '), '|');
}
console.log('--- ours: instr rep1/rep2, real, layout ms, phases');
for (const k of keys) {
  const r = rows.filter(x => x.key === k && x.tag);
  const o = rep => JSON.parse(readFileSync(`results/out-${k}-${rep}.json`, 'utf8'));
  const t1 = o('rep1').timings, t2 = o('rep2').timings;
  const f = t => `layout ${Math.round(t.layout)} | repair ${Math.round(t.repair)} (port res ${Math.round(t.portResolution)}) | stress ${Math.round(t.organicStress)} | sep ${Math.round(t.separation)} | place ${Math.round(t.placement)} | routing ${Math.round(t.routing)}`;
  console.log(k, `instr ${(r[0].instructions / 1e9).toFixed(2)}e9 / ${(r[1].instructions / 1e9).toFixed(2)}e9; load ${r[0].load.split(' ')[0]} / ${r[1].load.split(' ')[0]}`);
  console.log('   rep1', f(t1));
  console.log('   rep2', f(t2));
}
const meta = readdirSync('results').filter(f => f.startsWith('meta-') && !f.includes('rep') && !f.includes('default'));
console.log('--- variants'); for (const m of meta.sort()) { const j = JSON.parse(readFileSync('results/' + m, 'utf8')); console.log(j.key, j.tag, (j.instructions / 1e9).toFixed(2) + 'e9', j.real, 'load', j.load.split(' ')[0]); }
