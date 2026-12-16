// node summarize.mjs rows.jsonl : the table of the record from the rows of run.mjs.
import {readFileSync} from 'node:fs';
const rows = readFileSync(process.argv[2], 'utf8').trim().split('\n').map(l => JSON.parse(l));
const imps = rows.filter(r => r.edit === 'import');
console.log(`views ${imps.length}, imports ok ${imps.filter(r => r.ok).length}, import answers identical with the option ${imps.filter(r => r.sameAsDefault).length}`);
const med = a => { a = a.slice().sort((x, y) => x - y); return a.length ? a[a.length >> 1] : NaN; };
const f = x => x.toFixed(3);
for (const edit of ['add2', 'remove3', 'addEdge', 'compact']) {
  const rs = rows.filter(r => r.edit === edit);
  const ok = rs.filter(r => r.default?.kept !== undefined && r.warm?.kept !== undefined);
  const refused = rs.length - ok.length;
  const used = ok.filter(r => r.differs); // the option changed the answer: the path continues the drawing
  const same = ok.length - used.length;
  const sum = (set, m, k) => set.reduce((a, r) => a + r[m][k], 0);
  const share = (set, m, k = 'kept') => set.map(r => r[m][k] / r[m].of);
  const earlier = r => rows.find(i => i.view === r.view && i.edit === 'import').earlier;
  console.log(`\n## ${edit}: ${rs.length} views, ${refused} refused in both modes (a tree or radial area refuses the added node or edge), ${same} unchanged by the option (laid out from scratch), ${used.length} continued`);
  console.log(`kept within 1 unit, median share: default ${f(med(share(used, 'default')))}, warm ${f(med(share(used, 'warm')))}; after the common shift: default ${f(med(share(used, 'default', 'keptShifted')))}, warm ${f(med(share(used, 'warm', 'keptShifted')))}; views with warm >= 0.9: ${share(used, 'warm').filter(x => x >= 0.9).length} abs, ${share(used, 'warm', 'keptShifted').filter(x => x >= 0.9).length} shifted, of ${used.length}`);
  console.log(`totals over the continued views (earlier drawing / default edit / warm edit): overlaps ${used.reduce((a, r) => a + earlier(r).overlaps, 0)} / ${sum(used, 'default', 'overlaps')} / ${sum(used, 'warm', 'overlaps')}; hits ${used.reduce((a, r) => a + earlier(r).hits, 0)} / ${sum(used, 'default', 'hits')} / ${sum(used, 'warm', 'hits')}; crossings ${used.reduce((a, r) => a + earlier(r).crossings, 0)} / ${sum(used, 'default', 'crossings')} / ${sum(used, 'warm', 'crossings')}; bends ${used.reduce((a, r) => a + earlier(r).bends, 0)} / ${sum(used, 'default', 'bends')} / ${sum(used, 'warm', 'bends')}; area(k) ${used.reduce((a, r) => a + earlier(r).area, 0)} / ${sum(used, 'default', 'area')} / ${sum(used, 'warm', 'area')}; geometry issues ${used.reduce((a, r) => a + earlier(r).geom, 0)} / ${sum(used, 'default', 'geom')} / ${sum(used, 'warm', 'geom')}`);
  const worse = k => used.filter(r => r.warm[k] > r.default[k]).length;
  console.log(`views where warm is worse than the default edit: overlaps ${worse('overlaps')}, hits ${worse('hits')}, crossings ${worse('crossings')}, bends ${worse('bends')}, geometry ${worse('geom')}, area > 5 %: ${used.filter(r => r.warm.area > r.default.area * 1.05).length}; worse than the earlier drawing: overlaps ${used.filter(r => r.warm.overlaps > earlier(r).overlaps).length}, geometry ${used.filter(r => r.warm.geom > earlier(r).geom).length}`);
  console.log(`edges: drawn < edges: warm ${used.filter(r => r.warm.drawn < r.warm.edges).length}, default ${used.filter(r => r.default.drawn < r.default.edges).length}; direction not kept: ${used.filter(r => !r.warm.directed).length}`);
  const ratio = used.filter(r => r.default.instr && r.warm.instr).map(r => r.warm.instr / r.default.instr);
  console.log(`instructions warm / default: median ${f(med(ratio))}, cheaper in ${ratio.filter(x => x < 1).length} of ${ratio.length}; total ${(sum(used, 'default', 'instr') / 1e9).toFixed(0)}e9 default, ${(sum(used, 'warm', 'instr') / 1e9).toFixed(0)}e9 warm`);
}
