#!/usr/bin/env node
// Identity check for the ELK interactive set-up of the oracle (issue #452): lay a view out fresh, feed the same view back with the
// output positions as input, and see how much of the drawing comes back. If a configuration cannot return its own output nearly
// unchanged, it cannot be a stable baseline. Also tries frames (positions relative to the parent or absolute) and option variants.
// Usage: node oracle-elk-identity.mjs [--out FILE.jsonl] [--engine elk-rs|elkjs] [--first-variant-only]
// (elkjs is slow on the nested view: use --first-variant-only there.)
import {execFileSync} from 'node:child_process';
import {appendFileSync} from 'node:fs';
import {ROOT} from './lib.mjs';
import {elkLayout, INTERACTIVE_OPTIONS} from './elk-adapter.mjs';
import {median, pct, mean, r4} from './oracle-lib.mjs';

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const OUT = opt('--out', null);
const ENGINE = opt('--engine', 'elk-rs');
const FIRST_ONLY = args.includes('--first-variant-only');
const engine = ENGINE === 'elkjs' ? new (await import('elkjs')).default() : new (await import('@openedges/elk-layout')).default();

// Views: step 0 of the 12k open1 toggle chain (nested), and its leaves without parents (flat).
const BIN = process.env.ORACLE_CHAIN ?? `${ROOT}target/release/examples/oracle_chain`;
const first = (a) => JSON.parse(execFileSync(BIN, a, {encoding: 'utf8', maxBuffer: 2 ** 30}).split('\n')[0]).view;
const toView = v => ({nodes: v.nodes.map(n => ({id: n[0], parentId: n[5]})), edges: v.edges.map(e => ({id: e[0], source: e[2], target: e[3]})), defaultDirection: v.direction ?? 'lr'});
const nested = toView(first(['toggle', '12000', 'open1', '0', '1', 'control', 'view']));
// A flat view: the leaves of the nested view with the edges among them.
const parents = new Set(nested.nodes.map(n => n.parentId).filter(Boolean));
const leafView = {defaultDirection: nested.defaultDirection, nodes: nested.nodes.filter(n => !parents.has(n.id)).map(n => ({id: n.id, parentId: null}))};
const leafIds = new Set(leafView.nodes.map(n => n.id));
leafView.edges = nested.edges.filter(e => leafIds.has(e.source) && leafIds.has(e.target));

const SEP = {'elk.hierarchyHandling': 'SEPARATE_CHILDREN'};
const VARIANTS = {
  'current (root and containers: layering, crossing min., placement INTERACTIVE; interactiveLayout)': {},
  '+ considerModelOrder NODES_AND_EDGES': {extra: {'elk.layered.considerModelOrder.strategy': 'NODES_AND_EDGES'}},
  '+ cycleBreaking INTERACTIVE': {extra: {'elk.layered.cycleBreaking.strategy': 'INTERACTIVE'}},
  '+ cycleBreaking INTERACTIVE, considerModelOrder': {extra: {'elk.layered.cycleBreaking.strategy': 'INTERACTIVE', 'elk.layered.considerModelOrder.strategy': 'NODES_AND_EDGES'}},
  'hierarchyHandling SEPARATE_CHILDREN (fresh and interactive)': {extra: SEP, both: true},
  'SEPARATE_CHILDREN + considerModelOrder': {extra: {...SEP, 'elk.layered.considerModelOrder.strategy': 'NODES_AND_EDGES'}, both: true},
  'layering + crossing INTERACTIVE only (placement default)': {options: {'elk.interactiveLayout': 'true', 'elk.layered.layering.strategy': 'INTERACTIVE', 'elk.layered.crossingMinimization.strategy': 'INTERACTIVE'}},
  'placement SIMPLE with interactive layering and ordering': {options: {'elk.interactiveLayout': 'true', 'elk.layered.layering.strategy': 'INTERACTIVE', 'elk.layered.crossingMinimization.strategy': 'INTERACTIVE', 'elk.layered.nodePlacement.strategy': 'SIMPLE'}},
};

function displacement(a, b) {
  const d = [];
  for (const [id, p] of a) { const q = b.get(id); if (q) d.push(Math.hypot(q.x - p.x, q.y - p.y)); }
  return d;
}
async function run(label, view, variant, frame) {
  const fresh = await elkLayout(view, engine, variant.both ? {extraOptions: variant.extra} : {});
  const abs = new Map(fresh.nodes.map(n => [n.id, n]));
  const pos = new Map();
  for (const n of fresh.nodes) {
    const p = n.parentId && abs.get(n.parentId);
    pos.set(n.id, frame === 'relative' ? {x: n.x - (p?.x ?? 0), y: n.y - (p?.y ?? 0)} : {x: n.x, y: n.y});
  }
  let out, error = null;
  try { out = await elkLayout(view, engine, {interactive: pos, extraOptions: variant.extra ?? {}, interactiveOptions: variant.options ?? INTERACTIVE_OPTIONS}); } catch (e) { error = String(e.message ?? e).slice(0, 160); }
  const row = {check: 'elk-interactive-identity', engine: ENGINE, view: label, nodes: view.nodes.length, frame, variant: Object.keys(VARIANTS).find(k => VARIANTS[k] === variant)};
  if (error) Object.assign(row, {error});
  else {
    const d = displacement(abs, new Map(out.nodes.map(n => [n.id, n])));
    Object.assign(row, {compared: d.length, keptExact: r4(d.filter(x => x <= 0.01).length / d.length), keptWithin10: r4(d.filter(x => x <= 10).length / d.length), meanDisp: r4(mean(d)), p95Disp: r4(pct(d, 0.95)), maxDisp: r4(Math.max(...d))});
  }
  if (OUT) appendFileSync(OUT, JSON.stringify(row) + '\n');
  console.log(JSON.stringify(row).slice(0, 400));
}

for (const [label, view] of [['nested step-0 view of the 12k open1 chain', nested], ['flat leaves of that view', leafView]]) {
  for (const frame of ['relative', 'absolute']) {
    for (const v of (FIRST_ONLY ? Object.values(VARIANTS).slice(0, 1) : Object.values(VARIANTS))) await run(label, view, v, frame);
  }
}
// Determinism of the fresh layout itself.
{
  const a = await elkLayout(nested, engine), b = await elkLayout(nested, engine);
  const d = displacement(new Map(a.nodes.map(n => [n.id, n])), new Map(b.nodes.map(n => [n.id, n])));
  const row = {check: 'elk-fresh-twice', engine: ENGINE, view: 'nested', maxDisp: Math.max(...d)};
  if (OUT) appendFileSync(OUT, JSON.stringify(row) + '\n');
  console.log(JSON.stringify(row));
}
