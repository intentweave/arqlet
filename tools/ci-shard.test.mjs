// Tests of the test shards of CI (tools/ci-shard.mjs, tools/ci-shards.json, #1128): `node --test tools/ci-shard.test.mjs`.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { isRuntimeAll, modulesOf, testBinaries } from './ci-shard.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const tests = join(root, 'crates/runtime/tests');
const lists = JSON.parse(readFileSync(join(root, 'tools/ci-shards.json'), 'utf8')).runtime;
const allModules = modulesOf(readFileSync(join(tests, 'all.rs'), 'utf8'));

test('the shards name every module of tests/all.rs at most once, and one shard takes the rest', () => {
  const listed = Object.values(lists).flat().filter((m) => m !== '*');
  const twice = listed.filter((m, i) => listed.indexOf(m) !== i);
  assert.deepEqual(twice, [], 'in two shards');
  assert.deepEqual(
    listed.filter((m) => !allModules.includes(m)),
    [],
    'modules in tools/ci-shards.json that tests/all.rs does not have',
  );
  const rest = Object.entries(lists).filter(([, ms]) => ms.includes('*'));
  assert.equal(rest.length, 1, 'exactly one shard is ["*"] (every module no other shard lists)');
  assert.deepEqual(rest[0][1], ['*'], 'the "*" shard lists nothing else');
  assert.deepEqual(allModules.filter((m, i) => allModules.indexOf(m) !== i), [], 'a module declared twice');
});

test('no shard is empty and the names are runtime-N', () => {
  for (const [name, modules] of Object.entries(lists)) {
    assert.match(name, /^runtime-\d+$/);
    assert.ok(modules.length > 0, name);
  }
});

test('every test file of the runtime runs: a module of all.rs, or a test binary of its own that the shard `rest` runs', () => {
  const manifest = readFileSync(join(root, 'crates/runtime/Cargo.toml'), 'utf8');
  const own = [...manifest.matchAll(/^\[\[test\]\]\s*\nname = "([^"]+)"\s*\npath = "tests\/([^"]+)"/gm)].map((m) => m[2]);
  const files = readdirSync(tests).filter((f) => f.endsWith('.rs') && f !== 'all.rs');
  const asModules = new Set(allModules.map((m) => `${m}.rs`));
  // A helper that test files `include!` is compiled with them.
  for (const f of files) {
    for (const m of readFileSync(join(tests, f), 'utf8').matchAll(/include!\("([^"/]+\.rs)"\)/g)) asModules.add(m[1]);
  }
  // `autotests = false` (Cargo.toml): a file that is neither is never compiled, so its tests never run.
  assert.deepEqual(
    files.filter((f) => !asModules.has(f) && !own.includes(f)),
    [],
    'test files that no test binary includes',
  );
  assert.ok(own.includes('timings.rs'), 'timings.rs is a test binary of its own: phase timings are collected per process');
  for (const f of own.filter((o) => o !== 'all.rs')) assert.ok(files.includes(f), `${f} of Cargo.toml exists`);
});

test('modulesOf reads the module lines and ignores comments', () => {
  assert.deepEqual(modulesOf('//! doc\n#[path = "a.rs"]\nmod a;\n// mod no;\n#[path = "b.rs"]\n  mod b;\nfn mod_x() {}\n'), ['a', 'b']);
});

test('testBinaries keeps the runnable test executables of the cargo output', () => {
  const art = (over) =>
    JSON.stringify({
      reason: 'compiler-artifact',
      manifest_path: join(root, 'crates/runtime/Cargo.toml'),
      target: { name: 'all', kind: ['test'] },
      profile: { test: true },
      executable: '/t/deps/all-abc',
      ...over,
    });
  const out = [
    art({}),
    art({ profile: { test: false } }), // a library built for the tests to link
    art({ executable: null }), // no executable
    art({ target: { name: 'arqlet_runtime', kind: ['lib'] }, executable: '/t/deps/arqlet_runtime-1' }),
    JSON.stringify({ reason: 'build-finished', success: true }),
    'not json',
  ].join('\n');
  const found = testBinaries(out, root);
  assert.deepEqual(found.map((b) => `${b.dir} ${b.name} ${b.kind} ${b.file}`), [
    'crates/runtime all test all-abc',
    'crates/runtime arqlet_runtime lib arqlet_runtime-1',
  ]);
  assert.deepEqual(found.filter(isRuntimeAll).map((b) => b.file), ['all-abc']);
});
