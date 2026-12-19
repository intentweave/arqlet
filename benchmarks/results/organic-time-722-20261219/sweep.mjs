// node sweep.mjs BIN WORKDIR REPS [--timeout S] [--only NAME] [--options JSON] [--threads 1,4] [--set small|large]
// One process per run (`/usr/bin/time -l`), request `import` of a seeded graph (benchmarks/organic-import.mjs generator, seed 722),
// `defaultStrategy: "organic"`, `scene: false`, `timings: true`. One JSON line per run.
import {spawnSync} from 'node:child_process';
import {writeFileSync, mkdirSync} from 'node:fs';
import {createHash} from 'node:crypto';
const a = process.argv.slice(2);
const [bin, dir, reps] = [a[0], a[1], +a[2]];
const opt = (n, d) => (a.includes(n) ? a[a.indexOf(n) + 1] : d);
const timeout = +opt('--timeout', 600), only = opt('--only'), options = opt('--options') && JSON.parse(opt('--options'));
const threads = opt('--threads', '1,4').split(',').map(Number);
const ASPECTS = ['advisor', 'workplace', 'awards', 'works', 'studentOf', 'memberOf', 'influencedBy', 'collaboratedWith'];
function graph(nodes, edges, aspects, seed = 722) {
  let s = seed;
  const next = n => Math.floor(((s = (s * 1103515245 + 12345) % 2147483648) / 2147483648) * n);
  const ns = Array.from({length: nodes}, (_, i) => ({id: `q${i}`, kind: i % 3 === 0 ? 'person' : 'entity', label: `Q${i}`}));
  const es = Array.from({length: edges}, (_, i) => {
    const x = next(nodes);
    const b = next(5) === 0 ? next(nodes) : (x + 1 + next(12)) % nodes;
    return {id: `r${i}`, kind: ASPECTS[i % aspects], source: `q${x}`, target: `q${b === x ? (x + 1) % nodes : b}`};
  });
  return {nodes: ns, edges: es, defaultStrategy: 'organic'};
}
const INPUTS = [];
for (const e of [50, 100, 200, 300, 380, 506, 700, 1000, 2000]) INPUTS.push([`n200-e${e}`, 200, e]);
for (const e of [1000, 2000, 5000]) INPUTS.push([`n1000-e${e}`, 1000, e]);
for (const e of [10000]) INPUTS.push([`n1000-e${e}`, 1000, e]);
for (const e of [2000, 6000, 20000]) INPUTS.push([`n2000-e${e}`, 2000, e]);
for (const e of [5000, 25000]) INPUTS.push([`n5000-e${e}`, 5000, e]);
mkdirSync(dir, {recursive: true});
for (const [name, n, e] of INPUTS) {
  if (only && !only.split(',').includes(name)) continue;
  const g = graph(n, e, 8);
  for (const t of threads) {
    const req = JSON.stringify({op: 'import', graph: g, scene: false, timings: true, threads: t, limit: n, ...(options ? {options} : {})});
    const f = `${dir}/${name}-t${t}.json`;
    writeFileSync(f, req);
    for (let r = 0; r < reps; r++) {
      const p = spawnSync('/usr/bin/time', ['-l', bin], {input: req, maxBuffer: 1 << 30, timeout: timeout * 1000});
      const err = (p.stderr || '').toString();
      const num = re => { const m = re.exec(err); return m ? +m[1].replace(",", ".") : null; };
      const row = {input: name, nodes: n, edges: e, threads: t, rep: r};
      if (p.error) { console.log(JSON.stringify({...row, timedOut: true, timeoutS: timeout})); break; }
      const out = p.stdout.toString();
      let j; try { j = JSON.parse(out); } catch { j = {}; }
      const tm = j.timings || {};
      console.log(JSON.stringify({...row, ok: j.ok, error: j.error, instr: num(/(\d+)\s+instructions retired/), real: num(/([\d.,]+)\s+real/), user: num(/([\d.,]+)\s+user/), sys: num(/([\d.,]+)\s+sys/), maxrss: num(/(\d+)\s+maximum resident/),
        hash: createHash('sha256').update(out.replace(/"timings":\{[^}]*\}/, '')).digest('hex').slice(0, 16), ms: tm, diag: (j.layout?.diagnostics ?? j.diagnostics ?? undefined)}));
    }
  }
}
