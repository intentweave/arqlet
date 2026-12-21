// Provisional (#770): nets (`options.trunks: "sourcePort"`) on the frozen benchmark inputs. Each view is laid out without and
// with the option (default single pass) and measured by the same `metrics` operation, the edges of one net allowed to share
// lines. "ink" is the length of all lines with shared stretches counted once, "sum" the sum of the edges' route lengths.
// Gates: every edge has a route in its logical direction, no line-node hit more than without the option.
// LAYOUT_COMMAND=target/release/layout-command node benchmarks/eval/nets.mjs [--out benchmarks/results/NAME.json] [INPUT ...]
// #1018: `--arms off,ports` (a comma list of `trunks` values; the default is `off,sourcePort`) compares other values; `--set reference`
// reads the datasets of port-experiment.mjs from benchmarks/datasets (view limit 100) instead of the frozen inputs.
import {readFileSync, readdirSync, writeFileSync} from "node:fs";
import {spawnSync} from "node:child_process";
import {join} from "node:path";
import {ROOT, LAYOUT_COMMAND, normalizeArqlet, metrics} from "./lib.mjs";

const args = process.argv.slice(2);
const option = (flag, fallback) => { const i = args.indexOf(flag); return i < 0 ? fallback : args.splice(i, 2)[1]; };
const out = option("--out", null);
const arms = option("--arms", "off,sourcePort").split(",");
const reference = option("--set", "frozen") === "reference";
const dir = join(ROOT, reference ? "benchmarks/datasets" : "benchmarks/inputs");
const manifest = reference ? {inputs: []} : JSON.parse(readFileSync(join(dir, "manifest.json"), "utf8"));
const limits = Object.fromEntries(manifest.inputs.map(i => [i.name, i.viewLimit]));
const names = args.length ? args : reference
  ? ["network-vlan", "activity-order", "petri-net", "arqlet-pipeline", "cloud-architecture", "bpmn-pools", "uml-class", "layerweave-code"]
  : readdirSync(dir).filter(f => f.endsWith(".json") && f !== "manifest.json").map(f => f.slice(0, -5)).sort();

function call(request) {
  const r = spawnSync(LAYOUT_COMMAND, [], {input: JSON.stringify(request), encoding: "utf8", maxBuffer: 1 << 30});
  if (r.status !== 0) throw new Error(r.stderr);
  const response = JSON.parse(r.stdout);
  if (!response.ok) throw new Error(response.error);
  return response;
}

// The length of the union of axis-parallel segments (others counted whole).
function ink(edges) {
  const lines = new Map();
  let other = 0;
  for (const e of edges) for (let i = 0; i + 1 < e.points.length; i++) {
    const [a, b] = [e.points[i], e.points[i + 1]];
    const key = Math.abs(a.y - b.y) < 1e-6 ? `h${Math.round(a.y * 1000)}` : Math.abs(a.x - b.x) < 1e-6 ? `v${Math.round(a.x * 1000)}` : null;
    if (!key) { other += Math.hypot(a.x - b.x, a.y - b.y); continue; }
    const [lo, hi] = key[0] === "h" ? [Math.min(a.x, b.x), Math.max(a.x, b.x)] : [Math.min(a.y, b.y), Math.max(a.y, b.y)];
    if (!lines.has(key)) lines.set(key, []);
    lines.get(key).push([lo, hi]);
  }
  let total = other;
  for (const spans of lines.values()) {
    spans.sort((p, q) => p[0] - q[0]);
    let [lo, hi] = spans[0];
    for (const [a, b] of spans.slice(1)) {
      if (a > hi) { total += hi - lo; [lo, hi] = [a, b]; } else hi = Math.max(hi, b);
    }
    total += hi - lo;
  }
  return total;
}
// The shared stretches the scene names: the branches that two or more edges run on (the trunk counts once for its net).
const sharedSegments = scene => (scene.nets ?? []).reduce((n, net) => n + 1 + net.branches.filter(b => b.edges.length >= 2).length, 0);
const sum = edges => edges.reduce((s, e) => s + e.points.slice(1).reduce((t, p, i) => t + Math.hypot(p.x - e.points[i].x, p.y - e.points[i].y), 0), 0);

const rows = [];
for (const name of names) {
  const graph = JSON.parse(readFileSync(join(dir, `${name}.json`), "utf8"));
  const limit = limits[name] ?? (reference ? 100 : 150);
  const row = {name, limit};
  let base = null;
  for (const arm of arms) {
    const options = arm === "off" ? {} : {trunks: arm};
    const started = performance.now();
    const snapshot = call({op: "import", graph, limit, options}).snapshot;
    const ms = Math.round(performance.now() - started);
    const scene = call({op: "scene", snapshot}).scene;
    const drawn = normalizeArqlet(snapshot);
    drawn.buses = scene.buses ?? [];
    const m = metrics(drawn);
    const complete = drawn.edges.every(e => e.points.length >= 2);
    const edges = drawn.edges.map(e => `${e.id}:${e.source}>${e.target}`).sort().join();
    base ??= edges;
    row[arm] = {edges: drawn.edges.length, complete, sameEdges: edges === base, nets: (scene.nets ?? []).length,
      netEdges: (scene.nets ?? []).reduce((n, x) => n + x.edges.length, 0), junctions: (scene.junctions ?? []).length,
      crossings: m.crossings + m.sharedEndpointCrossings, hits: m.lineNodeHits, shared: m.sharedLinePairs, overlaps: m.siblingOverlaps,
      bends: m.bends, ink: Math.round(ink(drawn.edges)), sum: Math.round(sum(drawn.edges)), ms,
      geometryIssues: (snapshot.geometryIssues ?? []).length, sharedSegments: sharedSegments(scene),
      apart: (snapshot.layoutDiagnostics ?? []).filter(d => d.startsWith("Bus ")).length};
  }
  rows.push(row);
  const f = a => `nets ${a.nets}(${a.netEdges}e) cr ${a.crossings} hits ${a.hits} sh ${a.shared} b ${a.bends} ink ${a.ink} sum ${a.sum} seg ${a.sharedSegments} ${a.ms}ms${a.apart ? ` apart ${a.apart}` : ""}`;
  for (const arm of arms) console.log(name.padEnd(20), arm.padEnd(10), f(row[arm]), row[arm].complete && row[arm].sameEdges && !row[arm].geometryIssues ? "" : "INCOMPLETE");
}
const total = (arm, k) => rows.reduce((s, r) => s + r[arm][k], 0);
console.log("sum", ["crossings", "hits", "shared", "bends", "ink", "sum", "sharedSegments", "ms", "apart"].map(k => `${k} ${arms.map(arm => total(arm, k)).join(" -> ")}`).join(", "));
if (out) writeFileSync(out, JSON.stringify({kind: "nets", arms, rows}, null, 1) + "\n");
