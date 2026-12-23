import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mkdtempSync, mkdirSync, writeFileSync, readFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {releaseCheck, NPM_PACKAGES, NODE_PACKAGES} from './release-check.mjs';
import {NODE_PLATFORMS, platformFiles} from './node-platforms.mjs';

// A minimal repository with the files the check reads.
function repo({cargo = '0.9.0', dep = '0.9.0', npm = '0.9.0', engine = '0.9.0', changelog = '## 0.9.0 — 2026-12-01\n\nNotes.\n\n## 0.8.0 — 2026-11-22\n\nOld.\n'} = {}) {
  const root = mkdtempSync(join(tmpdir(), 'release-check-'));
  writeFileSync(join(root, 'Cargo.toml'), `[workspace]\nmembers = []\n\n[workspace.package]\nversion = "${cargo}"\nedition = "2021"\n\n[workspace.dependencies]\nserde = { version = "1" }\narqlet-model = { path = "crates/model", version = "=${dep}" }\narqlet-layout = { path = "crates/layout", version = "=0.9.0" }\n`);
  for (const p of NPM_PACKAGES) {
    mkdirSync(join(root, 'packages', p), {recursive: true});
    writeFileSync(join(root, 'packages', p, 'package.json'), JSON.stringify({name: p, version: npm}));
  }
  // @arqlet/node and its platform packages (ADR 0030).
  for (const p of NODE_PACKAGES) mkdirSync(join(root, 'packages', p), {recursive: true});
  writeFileSync(join(root, 'packages/node/package.json'), JSON.stringify({name: '@arqlet/node', version: npm,
    optionalDependencies: Object.fromEntries(NODE_PLATFORMS.map(p => [`@arqlet/node-${p.key}`, 'workspace:*']))}));
  for (const [path, content] of platformFiles(npm)) writeFileSync(join(root, path), content);
  mkdirSync(join(root, 'crates/model/src'), {recursive: true});
  writeFileSync(join(root, 'crates/model/src/lib.rs'), `pub const ENGINE_VERSION: &str = "${engine}";\n`);
  writeFileSync(join(root, 'packages/engine-client/engine-version.js'), `export const engineVersion = '${engine}';\n`);
  writeFileSync(join(root, 'packages/node/engine-version.js'), `export const engineVersion = '${engine}';\n`);
  writeFileSync(join(root, 'CHANGELOG.md'), `# Changelog\n\n## Unreleased\n\n${changelog}`);
  return root;
}

test('a consistent release passes and its CHANGELOG section is the notes', () => {
  const {problems, notes} = releaseCheck(repo(), '0.9.0', {previous: null});
  assert.deepEqual(problems, []);
  assert.equal(notes, '## 0.9.0 — 2026-12-01\n\nNotes.\n');
});

test('every mismatch is listed', () => {
  const {problems} = releaseCheck(repo({cargo: '0.8.0', dep: '0.8.0', npm: '0.8.1', engine: '0.8.5', changelog: ''}), '0.9.0', {previous: {tag: 'v0.8.0', engine: '0.8.0'}});
  // Cargo version, one dependency, every package, the CHANGELOG
  // section, the raised engine version that is not the release's, and its missing line.
  assert.equal(problems.length, 1 + 1 + NPM_PACKAGES.length + NODE_PACKAGES.length + 1 + 1 + 1, problems.join('\n'));
  assert.ok(problems.some(p => p.includes('arqlet-model: =0.8.0')));
  assert.ok(problems.some(p => p.startsWith('CHANGELOG.md')));
  assert.ok(problems.some(p => p.includes('ENGINE_VERSION 0.8.5')));
});

test('the engine version: raised for a changed default output, with its changelog line', () => {
  const previous = {tag: 'v0.8.0', engine: '0.8.0'};
  const log = line => `## 0.9.0 — 2026-12-01\n\n- Notes. Default output changed.\n\n${line}\n`;
  const raised = 'Engine version: 0.9.0 (records of earlier versions are refused)';
  assert.deepEqual(releaseCheck(repo({engine: '0.9.0', changelog: log(raised)}), '0.9.0', {previous}).problems, []);
  const stale = releaseCheck(repo({engine: '0.8.0', changelog: log('Engine version: unchanged')}), '0.9.0', {previous}).problems;
  assert.equal(stale.length, 1);
  assert.match(stale[0], /default output changed since v0\.8\.0.*still 0\.8\.0/);
  const noLine = releaseCheck(repo({engine: '0.9.0', changelog: '## 0.9.0 — 2026-12-01\n\n- Notes.\n'}), '0.9.0', {previous}).problems;
  assert.match(noLine.join(), /no line "Engine version: 0\.9\.0/);
  const same = releaseCheck(repo({engine: '0.8.0', changelog: '## 0.9.0 — 2026-12-01\n\n- Notes.\n\nEngine version: unchanged\n'}), '0.9.0', {previous}).problems;
  assert.deepEqual(same, []);
});

test('the repository itself is consistent for its current version', () => {
  const root = new URL('..', import.meta.url).pathname;
  const version = readFileSync(join(root, 'Cargo.toml'), 'utf8').match(/\[workspace\.package\][^[]*?\nversion\s*=\s*"([^"]+)"/)[1];
  assert.deepEqual(releaseCheck(root, version).problems, []);
});
