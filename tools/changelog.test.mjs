import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mkdtempSync, writeFileSync, mkdirSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {collect, readFragments} from './changelog.mjs';

const changelog = '# Changelog\n\nIntro.\n\n## Unreleased\n\n- **Old entry (#1).** Text.\n\n## 0.1.0 — 2026-01-01\n\n- First.\n';

test('fragments are appended at the end of Unreleased, before the last release', () => {
  const out = collect(changelog, ['- **A (#2).** a', '- **B (#3).** b\n  continued']);
  assert.equal(out, '# Changelog\n\nIntro.\n\n## Unreleased\n\n- **Old entry (#1).** Text.\n- **A (#2).** a\n- **B (#3).** b\n  continued\n\n## 0.1.0 — 2026-01-01\n\n- First.\n');
});

test('an empty Unreleased section and a changelog without releases', () => {
  assert.equal(collect('# C\n\n## Unreleased\n\n## 0.1.0\n', ['- x']), '# C\n\n## Unreleased\n\n- x\n\n## 0.1.0\n');
  assert.equal(collect('# C\n\n## Unreleased\n', ['- x']), '# C\n\n## Unreleased\n\n- x\n');
  assert.equal(collect(changelog, []), changelog);
  assert.throws(() => collect('# C\n', ['- x']), /Unreleased/);
});

test('fragments are read in issue order and checked', () => {
  const dir = join(mkdtempSync(join(tmpdir(), 'changelog-')), 'unreleased');
  mkdirSync(dir);
  writeFileSync(join(dir, '740-cache.md'), '- b\n');
  writeFileSync(join(dir, '96-small.md'), '- a\n');
  writeFileSync(join(dir, '.gitkeep'), '');
  assert.deepEqual(readFragments(dir).map(f => f.text), ['- a', '- b']);
  writeFileSync(join(dir, 'notes.md'), '- c\n');
  assert.throws(() => readFragments(dir), /<issue>-<slug>/);
});

test('a fragment that is not a list entry is refused', () => {
  const dir = join(mkdtempSync(join(tmpdir(), 'changelog-')), 'unreleased');
  mkdirSync(dir);
  writeFileSync(join(dir, '1-x.md'), 'Fixed something\n');
  assert.throws(() => readFragments(dir), /starts with "- "/);
});
