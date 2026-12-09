#!/usr/bin/env node
// Summarises the JSON lines of reads-parallel.mjs (files as arguments): per scenario, the median over runs of the latency of the
// slow reads, of the fastest and the slowest of the small reads, and of the sum of exclusive reads.
import {readFileSync} from 'node:fs';
const median = xs => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
for (const file of process.argv.slice(2)) {
  const runs = readFileSync(file, 'utf8').split('\n').filter(l => l.startsWith('{"scenario"')).map(JSON.parse);
  for (const scenario of [...new Set(runs.map(r => r.scenario))]) {
    const rs = runs.filter(r => r.scenario === scenario);
    const small = r => r.answers.filter(a => !a.name.startsWith('reach'));
    console.log(JSON.stringify({
      file, scenario, state: rs[0].state, pool: rs[0].pool, runs: rs.length,
      exclusiveReads: rs.reduce((n, r) => n + r.exclusiveReads, 0),
      reachIdsMs: median(rs.map(r => r.answers.find(a => a.name === 'reachIds').ms)),
      reachCountMs: median(rs.map(r => r.answers.find(a => a.name === 'reachCount').ms)),
      smallMedianOfMedians: median(rs.map(r => median(small(r).map(a => a.ms)))),
      smallMedianOfMax: median(rs.map(r => Math.max(...small(r).map(a => a.ms)))),
    }));
  }
}
