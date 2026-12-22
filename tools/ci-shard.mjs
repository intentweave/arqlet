#!/usr/bin/env node
// Shared test build and shards of the Rust tests in CI (#1128). One job builds every test binary once (`cargo test
// --no-run`); `pack` copies them with a manifest into a folder that the job uploads as an artifact; each shard job
// downloads it and `run` executes its share. The share of a shard:
//   runtime-N  the runtime's integration tests (crates/runtime/tests/all.rs) whose module is listed under that name in
//              tools/ci-shards.json
//   rest       every other test binary: the unit tests and integration tests of all crates (the runtime's own unit tests
//              and its other test binaries included), whole
// Usage:
//   node tools/ci-shard.mjs pack BUILD.json OUTDIR     BUILD.json is `cargo test --no-run --message-format=json`'s output
//   node tools/ci-shard.mjs run  DIR SHARD             DIR is the unpacked artifact; fails when any binary failed
// The binaries run as `cargo test` runs them: in the package's folder, with CARGO_MANIFEST_DIR set (the tests read their
// fixtures through the path that `env!("CARGO_MANIFEST_DIR")` fixed when they were built; the shard jobs check out the
// repository to the same path as the build job). Provisional.
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const RUNTIME_DIR = 'crates/runtime';

// The modules of a test binary file such as tests/all.rs: the names of its `mod x;` lines.
export function modulesOf(source) {
  return [...source.matchAll(/^\s*(?:pub\s+)?mod\s+([A-Za-z0-9_]+)\s*;/gm)].map((m) => m[1]);
}

// The test executables of `cargo test --no-run --message-format=json`: one entry per runnable test binary.
export function testBinaries(buildJson, workspaceRoot = root) {
  const out = [];
  for (const line of buildJson.split('\n')) {
    if (!line.startsWith('{')) continue;
    const m = JSON.parse(line);
    if (m.reason !== 'compiler-artifact' || !m.executable || !m.profile?.test) continue;
    out.push({
      dir: relative(workspaceRoot, dirname(m.manifest_path)).split('\\').join('/'),
      name: m.target.name,
      kind: m.target.kind[0],
      file: basename(m.executable),
      executable: m.executable,
    });
  }
  return out.sort((a, b) => `${a.dir}/${a.name}${a.kind}`.localeCompare(`${b.dir}/${b.name}${b.kind}`));
}

export const isRuntimeAll = (b) => b.dir === RUNTIME_DIR && b.name === 'all' && b.kind === 'test';

function pack(buildFile, outDir) {
  const binaries = testBinaries(readFileSync(buildFile, 'utf8'));
  if (!binaries.length) throw new Error(`no test binary in ${buildFile}`);
  mkdirSync(join(outDir, 'bin'), { recursive: true });
  for (const b of binaries) copyFileSync(b.executable, join(outDir, 'bin', b.file));
  writeFileSync(
    join(outDir, 'manifest.json'),
    JSON.stringify(binaries.map(({ executable, ...b }) => b), null, 1),
  );
  console.log(`packed ${binaries.length} test binaries`);
}

// A libtest run; returns true when it passed.
function runBinary(file, dir, args) {
  chmodSync(file, 0o755); // an artifact does not keep the executable bit
  const cwd = join(root, dir);
  const r = spawnSync(file, args, { cwd, stdio: 'inherit', env: { ...process.env, CARGO_MANIFEST_DIR: cwd } });
  return r.status === 0;
}

function listTests(file, dir) {
  chmodSync(file, 0o755);
  const cwd = join(root, dir);
  const r = spawnSync(file, ['--list'], { cwd, encoding: 'utf8', maxBuffer: 64 << 20, env: { ...process.env, CARGO_MANIFEST_DIR: cwd } });
  if (r.status !== 0) throw new Error(`${file} --list failed: ${r.stderr}`);
  return r.stdout.split('\n').filter((l) => l.endsWith(': test')).map((l) => l.slice(0, -': test'.length));
}

function run(dir, shard) {
  const manifest = JSON.parse(readFileSync(join(dir, 'manifest.json'), 'utf8'));
  const lists = JSON.parse(readFileSync(join(root, 'tools/ci-shards.json'), 'utf8')).runtime;
  const failed = [];
  if (shard !== 'rest' && !lists[shard]) throw new Error(`unknown shard ${shard}`);
  for (const b of manifest) {
    const file = resolve(dir, 'bin', b.file);
    const label = `${b.dir}/${b.name} (${b.kind})`;
    let args = [];
    if (isRuntimeAll(b)) {
      if (shard === 'rest') continue;
      // Tests are named `module::test`: select by the whole first segment, exactly (a plain filter is a substring match).
      const known = new Set(Object.values(lists).flat());
      const names = listTests(file, b.dir);
      const stray = [...new Set(names.map((n) => n.split('::')[0]))].filter((m) => !known.has(m));
      if (stray.length) throw new Error(`modules in no shard of tools/ci-shards.json: ${stray.join(', ')}`);
      const mine = new Set(lists[shard]);
      const chosen = names.filter((n) => mine.has(n.split('::')[0]));
      console.log(`${label}: ${chosen.length} of ${names.length} tests in shard ${shard}`);
      args = ['--exact', ...chosen];
    } else if (shard !== 'rest') continue;
    console.log(`=== ${label}`);
    if (!runBinary(file, b.dir, args)) failed.push(label);
  }
  if (failed.length) {
    console.error(`FAILED in shard ${shard}:\n  ${failed.join('\n  ')}`);
    process.exitCode = 1;
  } else console.log(`shard ${shard}: all passed`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [cmd, a, b] = process.argv.slice(2);
  if (cmd === 'pack' && a && b) pack(a, b);
  else if (cmd === 'run' && a && b) run(a, b);
  else {
    console.error('usage: ci-shard.mjs pack BUILD.json OUTDIR | run DIR SHARD');
    process.exit(2);
  }
}
