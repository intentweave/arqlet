#!/usr/bin/env node
// Which Rust tests a pull request needs (#1128). Reads the changed paths (one per line) on standard input and prints,
// as `name=value`, for the `changes` job of .github/workflows/ci.yml:
//   args     the cargo package arguments of the build: `--workspace`, or `-p A -p B` for the selected crates
//   crates   the selected crates, for the job summary (`all` when everything is selected)
//   runtime  true when the runtime is selected, so the runtime's integration-test shards run
//   shards   the test jobs as JSON, from tools/ci-shards.json (all of them with the runtime, `rest` alone without)
//
// A path inside a workspace crate selects that crate and, transitively, every crate that depends on it (normal, build or
// dev dependency, taken from `cargo metadata`): a change in `model` runs everything above it, a change in `query` the
// query crates and the runtime. A path that belongs to no crate asks tools/ci-changes.sh: documentation and JavaScript
// that no Rust test reads select nothing; everything else (the lock file, workspace manifests, `.github/`, `tools/`, the
// fixtures and datasets that tests read, a path of an unknown kind) selects everything. A change with no paths at all
// selects everything. `--all` prints the plan of a run that needs everything (main, releases).
// Used by .github/workflows/ci.yml; the rules are tested in tools/ci-crates.test.mjs.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');

// The workspace members of `cargo metadata --no-deps`: name, directory relative to the root, names of the workspace crates
// it depends on (`path` dependencies, of every kind).
export function workspacePackages(metadata) {
  const names = new Set(metadata.packages.map((p) => p.name));
  return metadata.packages.map((p) => ({
    name: p.name,
    dir: relative(metadata.workspace_root, dirname(p.manifest_path)).split('\\').join('/'),
    deps: [...new Set(p.dependencies.filter((d) => d.path && names.has(d.name)).map((d) => d.name))],
  }));
}

// Does a Rust test read this path or build from it? Asks the same rules that decide whether the Rust jobs run at all.
export function readByRustJobs(path) {
  const out = execFileSync('sh', [join(root, 'tools/ci-changes.sh')], { input: `${path}\n`, encoding: 'utf8' });
  return /^rust=true$/m.test(out);
}

// Selects the crates to test: { all: true } or { all: false, crates: [names] } (empty when no Rust test is affected).
export function select(paths, packages, rustReads = readByRustJobs) {
  const changed = new Set();
  let seen = false;
  for (const raw of paths) {
    const path = raw.trim();
    if (!path) continue;
    seen = true;
    const owner = packages.find((p) => path.startsWith(`${p.dir}/`));
    if (owner) changed.add(owner.name);
    else if (rustReads(path)) return { all: true };
  }
  if (!seen) return { all: true };
  // Reverse closure: whatever depends on a changed crate.
  const selected = new Set(changed);
  for (let grew = true; grew; ) {
    grew = false;
    for (const p of packages) {
      if (!selected.has(p.name) && p.deps.some((d) => selected.has(d))) {
        selected.add(p.name);
        grew = true;
      }
    }
  }
  return { all: false, crates: packages.map((p) => p.name).filter((n) => selected.has(n)) };
}

// The outputs of the `changes` job for a selection; `shardLists` is the parsed tools/ci-shards.json.
export function plan(selection, shardLists) {
  const runtimeShards = Object.keys(shardLists.runtime);
  const runtime = selection.all || selection.crates.includes('arqlet-runtime');
  const crates = selection.all ? 'all' : selection.crates.join(' ');
  return {
    args: selection.all ? '--workspace' : selection.crates.map((c) => `-p ${c}`).join(' '),
    crates,
    runtime: String(runtime),
    shards: JSON.stringify(runtime ? [...runtimeShards, 'rest'] : ['rest']),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const shardLists = JSON.parse(readFileSync(join(root, 'tools/ci-shards.json'), 'utf8'));
  let selection = { all: true };
  if (!process.argv.includes('--all')) {
    const metadata = JSON.parse(
      execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'], {
        cwd: root,
        encoding: 'utf8',
        maxBuffer: 64 << 20,
      }),
    );
    selection = select(readFileSync(0, 'utf8').split('\n'), workspacePackages(metadata));
  }
  for (const [k, v] of Object.entries(plan(selection, shardLists))) console.log(`${k}=${v}`);
}
