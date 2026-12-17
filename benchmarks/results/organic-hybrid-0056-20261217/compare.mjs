// node compare.mjs NAME=DIR ...: per-view table and totals for several runs of the 76 requests.
// Each DIR holds instr.txt (corpus.sh) and score.jsonl (score2.mjs output for that DIR's .out files).
import {readFileSync} from 'node:fs';
const sets = process.argv.slice(2).map(a => {
  const [name, dir] = a.split('=');
  const instr = Object.fromEntries(readFileSync(`${dir}/instr.txt`, 'utf8').trim().split('\n').map(l => l.split(' ')));
  const rows = Object.fromEntries(readFileSync(`${dir}/score.jsonl`, 'utf8').trim().split('\n').map(l => JSON.parse(l)).map(r => [r.name, r]));
  return {name, dir, instr, rows};
});
const key = r => JSON.stringify([r.geom, r.overlaps, r.hits, r.crossings, r.bends, r.area]);
const names = Object.keys(sets[0].rows).sort();
const cell = (s, n) => { const r = s.rows[n]; return `${(s.instr[n] / 1e9).toFixed(2)} g${r.geom} o${r.overlaps} h${r.hits} x${r.crossings} b${r.bends} a${r.area}`; };
console.log(['view', ...sets.map(s => s.name)].join(' | '));
const tot = sets.map(() => ({i: 0, g: 0, o: 0, h: 0, x: 0, b: 0}));
let differ = 0;
for (const n of names) {
  const same = sets.every(s => key(s.rows[n]) === key(sets[0].rows[n]));
  if (!same) differ++;
  console.log(`${n}${same ? ' (same)' : ''} | ${sets.map(s => cell(s, n)).join(' | ')}`);
  sets.forEach((s, k) => { const r = s.rows[n]; tot[k].i += +s.instr[n]; tot[k].g += r.geom; tot[k].o += r.overlaps; tot[k].h += r.hits; tot[k].x += r.crossings; tot[k].b += r.bends; });
}
console.log('\ntotals (instructions e9, geometry issues, overlaps, hits, crossings, bends); views whose geometry differs between the sets:', differ);
sets.forEach((s, k) => console.log(`${s.name}: ${(tot[k].i / 1e9).toFixed(1)} g${tot[k].g} o${tot[k].o} h${tot[k].h} x${tot[k].x} b${tot[k].b}`));
