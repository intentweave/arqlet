// Tests of the crate selection of CI (tools/ci-crates.mjs, #1128): `node --test tools/ci-crates.test.mjs`.
// The workspace is read from `cargo metadata`, so a new crate or dependency is covered without editing this file.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { plan, select, workspacePackages } from './ci-crates.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const metadata = JSON.parse(
  execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'], { cwd: root, encoding: 'utf8', maxBuffer: 64 << 20 }),
);
const packages = workspacePackages(metadata);
const shardLists = JSON.parse(readFileSync(join(root, 'tools/ci-shards.json'), 'utf8'));
const crates = (...paths) => select(paths, packages);

test('a leaf query crate selects itself and not the runtime', () => {
  for (const leaf of ['query-cli', 'query-wasm']) {
    const s = crates(`crates/${leaf}/src/main.rs`);
    assert.equal(s.all, false);
    assert.deepEqual(s.crates, [`arqlet-${leaf}`]);
    assert.equal(plan(s, shardLists).runtime, 'false');
    assert.equal(plan(s, shardLists).shards, '["rest"]');
  }
});

test('a query crate selects the query crates above it, and the runtime that depends on them', () => {
  const s = crates('crates/query/src/lib.rs');
  for (const c of ['arqlet-query', 'arqlet-query-cypher', 'arqlet-query-model', 'arqlet-query-json', 'arqlet-query-cli', 'arqlet-query-wasm', 'arqlet-runtime']) {
    assert.ok(s.crates.includes(c), c);
  }
  for (const c of ['arqlet-model', 'arqlet-layout', 'arqlet-routing', 'arqlet-scene', 'arqlet-view']) assert.ok(!s.crates.includes(c), c);
});

test('a layout change selects layout and everything above it, not what it depends on', () => {
  const s = crates('crates/layout/src/lib.rs');
  for (const c of ['arqlet-layout', 'arqlet-runtime', 'arqlet-wasm', 'arqlet-node', 'arqlet']) assert.ok(s.crates.includes(c), c);
  for (const c of ['arqlet-routing', 'arqlet-scene', 'arqlet-model', 'arqlet-query']) assert.ok(!s.crates.includes(c), c);
  const p = plan(s, shardLists);
  assert.equal(p.runtime, 'true');
  assert.equal(p.args.startsWith('-p arqlet-layout'), true);
  assert.deepEqual(JSON.parse(p.shards), [...Object.keys(shardLists.runtime), 'rest']);
});

test('the model crate, which everything depends on, selects every crate that has it in its tree', () => {
  const s = crates('crates/model/src/lib.rs');
  const dependents = packages.filter((p) => p.name !== 'arqlet-model').length;
  assert.ok(s.crates.length >= dependents - 3, `${s.crates.length} of ${packages.length}`);
  assert.ok(s.crates.includes('arqlet-runtime') && s.crates.includes('arqlet-layout'));
});

test('a dev dependency counts: the testkit selects the crates whose tests use it', () => {
  const s = crates('crates/testkit/src/lib.rs');
  for (const c of ['arqlet-layout', 'arqlet-routing', 'arqlet-query-cypher', 'arqlet-runtime']) assert.ok(s.crates.includes(c), c);
});

test('several paths select the union', () => {
  const s = crates('crates/query-cli/src/main.rs', 'crates/topology/src/lib.rs');
  assert.ok(s.crates.includes('arqlet-query-cli') && s.crates.includes('arqlet-topology') && s.crates.includes('arqlet-layout'));
});

test('a crate directory is not matched by a prefix of its name', () => {
  // `crates/query` must not claim `crates/query-cli/...`
  assert.deepEqual(crates('crates/query-cli/Cargo.toml').crates, ['arqlet-query-cli']);
});

test('workspace files, CI, tools, the lock file and test inputs select everything', () => {
  for (const path of [
    'Cargo.toml',
    'Cargo.lock',
    '.github/workflows/ci.yml',
    'tools/ci-shard.mjs',
    'rust-toolchain.toml',
    'examples/fixtures/small.json',
    'examples/cypher/oracle.py',
    'packages/viewer/fixtures/state-tcp.snapshot.json',
    'packages/contracts/src/generated/index.ts',
    'benchmarks/generate.py',
    'docs/query-support-matrix.md',
  ]) {
    assert.deepEqual(crates(path), { all: true }, path);
  }
});

test('an unknown path selects everything', () => {
  assert.deepEqual(crates('crates/new-crate/src/lib.rs'), { all: true });
  assert.deepEqual(crates('something-new/at-the-root.txt'), { all: true });
  assert.deepEqual(crates('crates/query-cli/src/main.rs', 'something-new/at-the-root.txt'), { all: true });
});

test('no paths at all select everything', () => {
  assert.deepEqual(select([], packages), { all: true });
  assert.deepEqual(select(['', '\n'], packages), { all: true });
});

test('documentation and JavaScript that no Rust test reads select no crate', () => {
  for (const path of ['docs/architecture.md', 'README.md', 'benchmarks/results/x.jsonl', 'packages/query/index.mjs', 'apps/playground/app.js']) {
    assert.deepEqual(crates(path), { all: false, crates: [] }, path);
  }
  // beside a crate file: only that crate
  assert.deepEqual(crates('docs/architecture.md', 'crates/query-cli/src/main.rs').crates, ['arqlet-query-cli']);
});

test('everything: main and releases', () => {
  const p = plan({ all: true }, shardLists);
  assert.equal(p.args, '--workspace');
  assert.equal(p.runtime, 'true');
  assert.deepEqual(JSON.parse(p.shards), [...Object.keys(shardLists.runtime), 'rest']);
  const out = execFileSync('node', [join(root, 'tools/ci-crates.mjs'), '--all'], { encoding: 'utf8' });
  assert.match(out, /^args=--workspace$/m);
  assert.match(out, /^runtime=true$/m);
});

test('the command reads paths from standard input', () => {
  const out = execFileSync('node', [join(root, 'tools/ci-crates.mjs')], { input: 'crates/query-wasm/src/lib.rs\n', encoding: 'utf8', cwd: root });
  assert.match(out, /^args=-p arqlet-query-wasm$/m);
  assert.match(out, /^runtime=false$/m);
  assert.match(out, /^shards=\["rest"\]$/m);
});
