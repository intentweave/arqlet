import {test} from 'node:test';
import assert from 'node:assert/strict';
import {engineLine, engineProblems, engineVersionIn, withEngineLine, previousRelease, DEFAULT_OUTPUT_MARKER} from './engine-version.mjs';

const prev = {tag: 'v0.20.0', engine: '0.20.0'};

test('the changelog line says unchanged or the new version', () => {
  assert.equal(engineLine('0.20.0', '0.20.0'), 'Engine version: unchanged');
  assert.equal(engineLine('0.21.0', '0.20.0'), 'Engine version: 0.21.0 (records of earlier versions are refused)');
  assert.equal(engineVersionIn('pub const ENGINE_VERSION: &str = "0.21.0";'), '0.21.0');
});

test('a changed default output needs a raised engine version', () => {
  const text = `- A change. ${DEFAULT_OUTPUT_MARKER}`;
  const problems = engineProblems({engine: '0.20.0', version: null, previous: prev, text});
  assert.equal(problems.length, 1);
  assert.match(problems[0], /default output changed since v0\.20\.0.*still 0\.20\.0/);
  assert.deepEqual(engineProblems({engine: '0.21.0', version: null, previous: prev, text}), []);
  assert.deepEqual(engineProblems({engine: '0.20.0', version: null, previous: prev, text: '- Nothing.'}), []);
});

test('a release needs its line, matching the engine version, and a raised version is the release version', () => {
  const ok = 'Engine version: 0.21.0 (records of earlier versions are refused)';
  assert.deepEqual(engineProblems({engine: '0.21.0', version: '0.21.0', previous: prev, text: `- x\n\n${ok}\n`}), []);
  assert.deepEqual(engineProblems({engine: '0.20.0', version: '0.21.0', previous: prev, text: '- x\n\nEngine version: unchanged\n'}), []);
  assert.match(engineProblems({engine: '0.21.0', version: '0.21.0', previous: prev, text: '- x\n'})[0], /no line "Engine version: 0\.21\.0/);
  assert.match(engineProblems({engine: '0.21.0', version: '0.21.0', previous: prev, text: 'Engine version: unchanged\n'})[0], /expected "Engine version: 0\.21\.0/);
  assert.match(engineProblems({engine: '0.20.5', version: '0.21.0', previous: prev, text: 'Engine version: 0.20.5 (records of earlier versions are refused)\n'})[0], /not the release version 0\.21\.0/);
});

test('the line is written at the end of Unreleased and replaced, not repeated', () => {
  const log = '# C\n\n## Unreleased\n\n- a\n\n## 0.1.0 — 2026-01-01\n\n- First.\n';
  const once = withEngineLine(log, 'Engine version: unchanged');
  assert.equal(once, '# C\n\n## Unreleased\n\n- a\n\nEngine version: unchanged\n\n## 0.1.0 — 2026-01-01\n\n- First.\n');
  assert.equal(withEngineLine(once, 'Engine version: unchanged'), once);
  assert.equal(withEngineLine('# C\n\n## Unreleased\n', 'L'), '# C\n\n## Unreleased\n\nL\n');
  assert.equal(withEngineLine('# C\n\n## Unreleased\n\n## 0.1.0\n', 'L'), '# C\n\n## Unreleased\n\nL\n\n## 0.1.0\n');
  assert.throws(() => withEngineLine('# C\n', 'L'), /Unreleased/);
});

test('the previous release is read from the git tags of this repository', () => {
  const root = new URL('..', import.meta.url).pathname;
  const found = previousRelease(root);
  if (found) assert.match(found.engine, /^\d+\.\d+\.\d+/); // no tags in a shallow clone: nothing to compare
  assert.equal(previousRelease('/nonexistent-dir'), null);
});
