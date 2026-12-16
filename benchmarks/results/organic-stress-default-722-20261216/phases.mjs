import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
const [bin, dir, reps, ...names] = process.argv.slice(2);
for (const n of names) {
  const rows = [];
  for (let r = 0; r < +reps; r++) {
    const p = spawnSync('/usr/bin/time', ['-l', bin], {input: readFileSync(`${dir}/${n}.json`), maxBuffer: 1 << 30});
    const j = JSON.parse(p.stdout.toString());
    const ins = +/(\d+)\s+instructions retired/.exec(p.stderr.toString())[1];
    rows.push({t: j.timings, ins});
  }
  const min = k => Math.min(...rows.map(r => r.t[k]));
  console.log(JSON.stringify({n, ins: +(rows[0].ins / 1e9).toFixed(2), total: min('total'), layout: min('layout'), stress: min('organicStress'), sep: min('separation'), placement: min('placement'), repair: min('repair'), port: min('portResolution'), routing: min('routing')}));
}
