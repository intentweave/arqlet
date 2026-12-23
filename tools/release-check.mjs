// Release check (#120): the version of a release must be the same everywhere before anything is published.
//
//   node tools/release-check.mjs 0.9.0                 checks the version (exit 1 with every mismatch listed)
//   node tools/release-check.mjs v0.9.0 --notes FILE   also writes the CHANGELOG section of that version to FILE
//   node tools/release-check.mjs --engine              the engine version of the unreleased tree against the last release tag
//
// Checked: `version` in `[workspace.package]` of Cargo.toml, every internal `=x.y.z` in `[workspace.dependencies]`, the
// `version` of the published npm packages, and a `## x.y.z — date` section in CHANGELOG.md, and the engine version
// (tools/engine-version.mjs): raised when the section says `Default output changed.`, with its line "Engine version: ...".
import {readFileSync, writeFileSync} from 'node:fs';
import {join, dirname} from 'node:path';
import {fileURLToPath} from 'node:url';
import {NODE_PLATFORMS, platformFiles} from './node-platforms.mjs';
import {engineVersionIn, engineProblems, previousRelease, currentEngineVersion, DEFAULT_OUTPUT_MARKER} from './engine-version.mjs';
import {readFragments} from './changelog.mjs';

export const NPM_PACKAGES = ['contracts', 'engine-client', 'viewer', 'arqlet', 'query'];
/** `@arqlet/node` and its platform packages (ADR 0030): published last, from the binaries the release workflow builds. */
export const NODE_PACKAGES = ['node', ...NODE_PLATFORMS.map(p => `node-${p.key}`)];

/** The mismatches for `version` in the repository at `root` (empty when it is consistent), and the CHANGELOG section. */
export function releaseCheck(root, version, {previous = previousRelease(root, version)} = {}) {
  const problems = [];
  const cargo = readFileSync(join(root, 'Cargo.toml'), 'utf8');
  const pkg = cargo.match(/\[workspace\.package\][^[]*?\nversion\s*=\s*"([^"]+)"/);
  if (!pkg) problems.push('Cargo.toml: no version in [workspace.package]');
  else if (pkg[1] !== version) problems.push(`Cargo.toml [workspace.package]: version ${pkg[1]}, expected ${version}`);
  const deps = cargo.split(/\n\[/).find(s => s.startsWith('workspace.dependencies]')) ?? '';
  for (const m of deps.matchAll(/^(arqlet[\w-]*)\s*=\s*\{[^}]*path\s*=\s*"[^"]+"[^}]*version\s*=\s*"=([^"]+)"/gm)) {
    if (m[2] !== version) problems.push(`Cargo.toml [workspace.dependencies] ${m[1]}: =${m[2]}, expected =${version}`);
  }
  if (!/^arqlet[\w-]*\s*=\s*\{[^}]*path/m.test(deps)) problems.push('Cargo.toml: no internal workspace dependencies found');
  const engine = engineVersionIn(readFileSync(join(root, 'crates/model/src/lib.rs'), 'utf8'));
  for (const p of NPM_PACKAGES) {
    const json = JSON.parse(readFileSync(join(root, 'packages', p, 'package.json'), 'utf8'));
    if (json.version !== version) problems.push(`packages/${p}/package.json (${json.name}): ${json.version}, expected ${version}`);
  }
  for (const p of NODE_PACKAGES) {
    const json = JSON.parse(readFileSync(join(root, 'packages', p, 'package.json'), 'utf8'));
    if (json.version !== version) problems.push(`packages/${p}/package.json (${json.name}): ${json.version}, expected ${version}`);
    if (json.private) problems.push(`packages/${p}/package.json (${json.name}): still private`);
  }
  const node = JSON.parse(readFileSync(join(root, 'packages/node/package.json'), 'utf8'));
  for (const p of NODE_PLATFORMS) {
    const spec = node.optionalDependencies?.[`@arqlet/node-${p.key}`];
    if (spec !== 'workspace:*') problems.push(`packages/node/package.json: optionalDependencies @arqlet/node-${p.key} is ${spec}, expected workspace:* (pnpm pack makes it the exact version)`);
  }
  // Apart from the version (reported above), the platform packages are what tools/node-platforms.mjs generates.
  for (const [path, content] of platformFiles(node.version)) {
    let have = null;
    try { have = readFileSync(join(root, path), 'utf8'); } catch { /* missing */ }
    if (have !== content) problems.push(`${path} is missing or out of date (node tools/node-platforms.mjs --write)`);
  }
  const changelog = readFileSync(join(root, 'CHANGELOG.md'), 'utf8');
  const escaped = version.replace(/[.+]/g, '\\$&');
  const start = changelog.search(new RegExp(`^## ${escaped}( |$)`, 'm'));
  let notes = '';
  if (start < 0) problems.push(`CHANGELOG.md: no section "## ${version} — <date>"`);
  else {
    const rest = changelog.slice(start);
    const next = rest.slice(3).search(/^## /m);
    notes = (next < 0 ? rest : rest.slice(0, next + 3)).trim() + '\n';
  }
  // The engine version a snapshot carries (#1130): raised, to this release's version, when the release changes the default
  // output; the changelog section says which (0.18.0 and 0.19.0 shipped with 0.17.0 by mistake).
  const exported = /export const engineVersion = '([^']+)'/.exec(readFileSync(join(root, 'packages/engine-client/engine-version.js'), 'utf8'))?.[1];
  if (exported !== engine) problems.push(`packages/engine-client/engine-version.js: engineVersion ${exported}, ENGINE_VERSION is ${engine}`);
  const nodeCopy = /export const engineVersion = '([^']+)'/.exec(readFileSync(join(root, 'packages/node/engine-version.js'), 'utf8'))?.[1];
  if (nodeCopy !== engine) problems.push(`packages/node/engine-version.js: engineVersion ${nodeCopy}, ENGINE_VERSION is ${engine}`);
  problems.push(...engineProblems({engine, version, previous, text: notes}));
  return {problems, notes};
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const arg = process.argv[2];
  if (arg === '--engine') {
    const root = join(dirname(fileURLToPath(import.meta.url)), '..');
    const dir = join(root, 'changes', 'unreleased');
    const unreleased = /^## Unreleased\n([\s\S]*?)(?=^## )/m.exec(readFileSync(join(root, 'CHANGELOG.md'), 'utf8'))?.[1] ?? '';
    const text = [unreleased, ...readFragments(dir).map(f => f.text)].join('\n');
    const previous = previousRelease(root);
    const problems = engineProblems({engine: currentEngineVersion(root), version: null, previous, text});
    if (problems.length) { for (const p of problems) console.error(`- ${p}`); process.exit(1); }
    console.log(`ENGINE_VERSION ${currentEngineVersion(root)} is consistent with ${previous?.tag ?? 'no earlier release'} (marker: "${DEFAULT_OUTPUT_MARKER}").`);
    process.exit(0);
  }
  if (!arg) { console.error('usage: node tools/release-check.mjs VERSION [--notes FILE]'); process.exit(2); }
  const version = arg.replace(/^v/, '');
  const root = join(dirname(fileURLToPath(import.meta.url)), '..');
  const {problems, notes} = releaseCheck(root, version);
  if (problems.length) {
    console.error(`Release ${version} is not consistent:`);
    for (const p of problems) console.error(`- ${p}`);
    process.exit(1);
  }
  const at = process.argv.indexOf('--notes');
  if (at > 0) writeFileSync(process.argv[at + 1], notes);
  console.log(`Release ${version}: Cargo.toml, the internal crate versions, the engine version, ${NPM_PACKAGES.length + NODE_PACKAGES.length} npm packages and CHANGELOG.md agree.`);
}
