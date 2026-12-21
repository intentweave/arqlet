// #295: the export path from a graph file to an SVG file. Needs a built layout-command (ARQLET_LAYOUT_COMMAND or
// target/{release,fast,debug}); without one the test is skipped.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {join} from 'node:path';

const ROOT = new URL('../', import.meta.url).pathname;
const command = process.env.ARQLET_LAYOUT_COMMAND ?? ['release', 'fast', 'debug'].map(p => `${ROOT}target/${p}/layout-command`).find(existsSync);
const run = args => spawnSync('node', [`${ROOT}tools/graph-to-svg.mjs`, ...args], {encoding: 'utf8', env: {...process.env, ...(command ? {ARQLET_LAYOUT_COMMAND: command} : {})}});
const small = `${ROOT}examples/fixtures/small.json`;

test('a graph file becomes a standalone SVG file', {skip: !command && 'no layout-command built'}, () => {
  const out = join(mkdtempSync(join(tmpdir(), 'svg-')), 'small.svg');
  const result = run([small, '--out', out, '--title', 'Small']);
  assert.equal(result.status, 0, result.stderr);
  const svg = readFileSync(out, 'utf8');
  assert.ok(svg.startsWith('<svg ') && svg.includes('xmlns="http://www.w3.org/2000/svg"') && svg.includes('viewBox='));
  assert.ok(svg.includes('<title>Small</title>') && svg.includes('data-node-id='));
});

test('without --out the SVG goes to stdout; a style preset and the limit are taken', {skip: !command && 'no layout-command built'}, () => {
  const plain = run([small]), metro = run([small, '--style', 'metro']), few = run([`${ROOT}examples/fixtures/mixed-layouts.json`, '--limit', '5']);
  for (const r of [plain, metro, few]) assert.equal(r.status, 0, r.stderr);
  assert.ok(plain.stdout.startsWith('<svg '));
  assert.notEqual(plain.stdout, metro.stdout);
  assert.equal((few.stdout.match(/data-node-id=/g) ?? []).length, 5);
});

test('bad arguments are refused with a message', () => {
  assert.notEqual(run([]).status, 0);
  const unknown = run([small, '--style', 'nope']);
  assert.notEqual(unknown.status, 0);
  assert.match(unknown.stderr, /style/);
});
