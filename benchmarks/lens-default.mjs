// The measurement of benchmarks/results/lens-default-20261212.md (#530, ADR 0034 section 13): per graph and mode, the clusters of the
// overview, the communities, the largest container, the roots, how many source containers are still clusters, and a sha-256 of
// the whole answer (without its `version`) so that two modes or two builds can be compared byte for byte. One process per request
// (the native `layout-command`, `--profile fast`), the best wall time of REPS runs (the times include parsing the graph and
// are only meaningful on an idle machine).
//
//   cargo build --profile fast -p arqlet-runtime --bin layout-command
//   node benchmarks/lens-default.mjs [--reps 3] GRAPH.json ...
//
// `LAYOUT_COMMAND` names another build (for a before and after comparison: the digests of the unchanged modes must be equal).
import {readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {basename} from 'node:path';

const args = process.argv.slice(2);
const repsAt = args.indexOf('--reps');
const reps = repsAt >= 0 ? Number(args.splice(repsAt, 2)[1]) : 3;
const command = process.env.LAYOUT_COMMAND ?? new URL('../target/fast/layout-command', import.meta.url).pathname;
const modes = [['default (no option)', {}], ['containment: false', {containment: false}], ['containment: true', {containment: true}],
  ...[60, 120, 250, 500].map(split => [`split ${split}`, {containment: {split}}])];

function run(graph, options) {
  const input = JSON.stringify({op: 'overview', graph, options});
  let best = Infinity, answer = null;
  for (let i = 0; i < reps; i++) {
    const started = performance.now();
    const out = spawnSync(command, {input, encoding: 'utf8', maxBuffer: 1 << 30});
    best = Math.min(best, performance.now() - started);
    if (out.status !== 0) throw Error(`layout-command: ${out.status ?? out.signal} ${out.stderr}`);
    answer = JSON.parse(out.stdout);
  }
  if (!answer.ok) throw Error(answer.error);
  return {answer, ms: best};
}

for (const file of args) {
  const graph = JSON.parse(readFileSync(file, 'utf8'));
  const sourceContainers = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  console.log(`## ${basename(file)}: ${graph.nodes.length} nodes, ${graph.edges.length} edges, ${sourceContainers.size} source containers`);
  for (const [name, options] of modes) {
    const {answer, ms} = run(graph, options);
    const {ids, parent} = answer.overview;
    const children = new Map();
    for (const p of parent) if (p >= 0) children.set(p, (children.get(p) ?? 0) + 1);
    const kept = ids.filter(id => sourceContainers.has(id)).length;
    const {version, ...rest} = answer.overview;
    const digest = createHash('sha256').update(JSON.stringify(rest)).digest('hex').slice(0, 12);
    console.log(`  ${name.padEnd(20)} clusters=${children.size} communities=${ids.filter(id => id.startsWith('community:')).length} largest=${Math.max(0, ...children.values())} roots=${parent.filter(p => p < 0).length} kept=${kept}/${sourceContainers.size} digest=${digest} best=${(ms / 1000).toFixed(2)}s`);
  }
}
