#!/usr/bin/env node
// One layout run of an external engine in its own process (so the parent can measure peak memory and enforce a timeout).
// Usage: node oracle-engine-run.mjs elkjs|elk-rs VIEW.json OUT.json [POSITIONS.json]
// POSITIONS.json (optional): {id: {x, y}} relative to the parent: ELK's interactive mode (elk-adapter.mjs `interactive`).
// VIEW.json: {nodes: [{id, parentId}], edges: [{id, source, target}], defaultDirection}. Evaluation only (issue #452).
import {readFileSync, writeFileSync} from 'node:fs';
import {elkLayout} from './elk-adapter.mjs';

const [engineName, viewPath, outPath, positionsPath] = process.argv.slice(2);
const view = JSON.parse(readFileSync(viewPath, 'utf8'));
let engine;
if (engineName === 'elkjs') {
  const ELK = (await import('elkjs')).default;
  engine = new ELK();
} else if (engineName === 'elk-rs') {
  const ElkRs = (await import('@openedges/elk-layout')).default;
  engine = new ElkRs();
} else throw new Error(`unknown engine ${engineName}`);

// One warm-up on a small graph (JIT, WASM or module start-up), not counted.
const warm = {nodes: Array.from({length: 40}, (_, i) => ({id: `w${i}`, parentId: null})), edges: Array.from({length: 39}, (_, i) => ({id: `we${i}`, source: `w${i}`, target: `w${i + 1}`})), defaultDirection: 'lr'};
await elkLayout(warm, engine);

const interactive = positionsPath ? new Map(Object.entries(JSON.parse(readFileSync(positionsPath, 'utf8')))) : null;
const out = await elkLayout(view, engine, {interactive});
writeFileSync(outPath, JSON.stringify({nodes: out.nodes, edges: out.edges, ms: out.ms, prepareMs: out.prepareMs, normalizeMs: out.normalizeMs}));
console.log(JSON.stringify({layoutMs: out.ms, maxRssKB: process.resourceUsage().maxRSS}));
