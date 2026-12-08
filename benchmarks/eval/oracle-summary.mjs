#!/usr/bin/env node
// Markdown tables from the raw rows of oracle-stability.mjs and oracle-quality.mjs (issue #452).
// Usage: node oracle-summary.mjs stability FILE.jsonl | quality FILE.jsonl
import {readFileSync} from 'node:fs';
import {median, pct, mean, r2} from './oracle-lib.mjs';

const [kind, file] = process.argv.slice(2);
const rows = readFileSync(file, 'utf8').trim().split('\n').map(l => JSON.parse(l));
const f = (v, d = 2) => v == null ? '-' : (Math.round(v * 10 ** d) / 10 ** d).toString();
const share = v => v == null ? '-' : `${f(v * 100, 1)} %`;

if (kind === 'stability') {
  const series = new Map();
  for (const r of rows) {
    const key = `${r.kind}|${r.n}|${r.state}`;
    if (!series.has(key)) series.set(key, {steps: [], times: [], start: null, end: null, notes: []});
    const s = series.get(key);
    if (r.summary === 'series-start') s.start = r.load1;
    else if (r.summary === 'series-end') s.end = r.load1;
    else if (r.summary === 'times') s.times.push(r);
    else if (r.summary) s.notes.push(r);
    else if (r.step > 0) s.steps.push(r);
  }
  for (const [key, s] of series) {
    const [k, n, state] = key.split('|');
    const peak = Math.max(s.start ?? 0, s.end ?? 0, ...s.times.flatMap(t => t.loads.flat()));
    const busy = peak > 4;
    console.log(`\n### ${k} chain, ${n} source nodes, ${state}  (load average at start ${s.start}, at end ${s.end}, highest during the repetitions ${peak}${busy ? '; above 4: times indicative' : ''})\n`);
    console.log('| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |');
    console.log('|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|');
    // Steps where `localPatch` kept the drawing (a property-only write): left out of the last share, for every mode.
    const keptSteps = new Set(s.steps.filter(r => r.mode === 'localPatch' && r.outcome === 'kept').map(r => r.step));
    const groups = new Map();
    for (const r of s.steps) { const g = `${r.engine} ${r.mode}`; if (!groups.has(g)) groups.set(g, []); groups.get(g).push(r); }
    for (const [g, v] of groups) {
      const [engine, mode] = g.split(' ');
      const t = s.times.find(x => x.engine === engine && x.mode === mode);
      // Times: median of the repetitions per step (Arqlet); external engines carry the median of their runs in `ms`.
      const ms = t ? t.medianMsByStep.slice(1) : v.map(r => r.ms);
      const out = {};
      for (const r of v) { const o = r.outcome.startsWith('declined') ? 'declined' : r.outcome; out[o] = (out[o] ?? 0) + 1; }
      const w = a => mean(a.filter(x => x != null));
      const flips = v.reduce((a, r) => a + r.rankFlips, 0), pairs = v.reduce((a, r) => a + r.rankPairs, 0);
      const oflips = v.reduce((a, r) => a + r.orderFlips, 0), opairs = v.reduce((a, r) => a + r.orderPairs, 0);
      const elig = v.reduce((a, r) => a + r.eligibleEdges, 0), chg = v.reduce((a, r) => a + r.eligibleChanged, 0);
      const un = v.reduce((a, r) => a + r.unchanged, 0);
      const alignedTol = v.reduce((a, r) => a + (r.keepAlignedTol ?? NaN) * r.unchanged, 0);
      const vx = v.filter(r => !keptSteps.has(r.step));
      const unx = vx.reduce((a, r) => a + r.unchanged, 0), exx = vx.reduce((a, r) => a + r.keepExact * r.unchanged, 0);
      const exact = v.reduce((a, r) => a + r.keepExact * r.unchanged, 0), tol = v.reduce((a, r) => a + r.keepTol * r.unchanged, 0);
      console.log(`| ${g} | ${v.length} | ${f(median(v.map(r => r.boxes)), 0)} | ${share(un ? exact / un : null)} | ${share(un ? tol / un : null)} | ${v[0].keepAlignedTol === undefined ? 'n/a' : share(un ? alignedTol / un : null)} | ${keptSteps.size ? share(unx ? exx / unx : null) : '-'} | ${f(w(v.map(r => r.meanDisp)), 1)} | ${f(median(v.map(r => r.p95Disp)), 1)} | ${pairs ? `${flips} of ${pairs} (${f(flips / pairs * 100, 2)} %)` : '-'} | ${opairs ? `${oflips} of ${opairs} (${f(oflips / opairs * 100, 1)} %)` : '-'} | ${elig ? `${chg} of ${elig}` : 'no eligible'} | ${f(median(ms), 1)} | ${f(pct(ms, 0.95), 1)} | ${Object.entries(out).map(([k2, c]) => `${k2} ${c}`).join(', ')} |`);
    }
    for (const x of s.notes) console.log(`\n- ${x.summary}: ${x.engine ?? ''} ${x.mode ?? ''} ${x.reason ?? ''} ${x.afterStep != null ? 'after step ' + x.afterStep : ''}${x.step != null ? ' at step ' + x.step : ''}`);
  }
} else if (kind === 'quality') {
  console.log('| view | nodes | edges | engine | status | layout ms (median of runs; Arqlet: process wall) | process wall ms (median) | peak RSS MB (max over runs) | crossings | bends | line-node hits | area | length | sibling overlaps | load (start/end) |');
  console.log('|---|---:|---:|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|');
  for (const r of rows.filter(r => r.engine)) {
    const m = r.metrics ?? {};
    console.log(`| ${r.view} | ${r.nodes} | ${r.edges} | ${r.engine} | ${r.status === 'ok' ? 'ok' : `${r.status}${r.error ? ' (' + r.error.slice(0, 60).replace(/\|/g, '/') + ')' : ''}`} | ${r.msMedian ?? '-'} (${r.runs}) | ${r.wallMsMedian ?? '-'} | ${r.peakRssMB ?? (r.rssBytes ? f(r.rssBytes / 2 ** 20, 0) : '-')} | ${m.crossings ?? '-'} | ${m.bends ?? '-'} | ${m.lineNodeHits ?? '-'} | ${m.area != null ? f(m.area / 1e6, 2) + ' M' : '-'} | ${m.length != null ? f(m.length / 1e3, 1) + ' k' : '-'} | ${m.siblingOverlaps ?? '-'} | ${r.load1Start}/${r.load1End}${r.loadAbove4 ? ' (indicative)' : ''} |`);
  }
}
