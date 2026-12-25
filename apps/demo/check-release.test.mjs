// The release check (check-release.mjs, #1211): it names every placeholder and passes a folder that has none.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawnSync} from 'node:child_process';
import {placeholders, releaseProblems, REQUIRED_PAGES} from './check-release.mjs';
import {IMPRINT, missingFooterLinks} from './check-links.mjs';

const folder = pages => {
  const dir = mkdtempSync(join(tmpdir(), 'release-check-'));
  for (const [name, html] of Object.entries(pages)) writeFileSync(join(dir, name), html);
  return dir;
};
const run = dir => spawnSync(process.execPath, [join(import.meta.dirname, 'check-release.mjs'), dir], {encoding: 'utf8'});

test('the pages as committed fail the check, which names each placeholder', () => {
  const found = REQUIRED_PAGES.flatMap(p => placeholders(readFileSync(join(import.meta.dirname, p), 'utf8')));
  assert.deepEqual(found, ['privacy-controller', 'privacy-hosting', 'privacy-legal-basis', 'privacy-rights', 'privacy-date']);
});

test('one placeholder left fails the command and is named; marker text without a name is found too', () => {
  const dir = folder({'privacy.html': '<p data-placeholder="privacy-date">[TO BE SUPPLIED: x]</p>', 'other.html': '<p>TO BE SUPPLIED</p>'});
  const result = run(dir);
  assert.equal(result.status, 1);
  assert.match(result.stdout, /privacy\.html: placeholder privacy-date/);
  assert.match(result.stdout, /other\.html: placeholder \(unnamed\)/);
  rmSync(dir, {recursive: true});
});

test('filled pages pass; a missing page or folder does not', () => {
  const dir = folder({'privacy.html': '<p>text</p>'});
  assert.equal(run(dir).status, 0);
  rmSync(join(dir, 'privacy.html'));
  assert.deepEqual(releaseProblems(dir), ['privacy.html: the page is missing']);
  rmSync(dir, {recursive: true});
  assert.equal(releaseProblems(dir).length, 1);
});

test('every page of the demo links the imprint and the privacy note from its footer', () => {
  for (const page of ['index.html', 'tryit.html', 'notices.html', ...REQUIRED_PAGES]) {
    assert.deepEqual(missingFooterLinks(readFileSync(join(import.meta.dirname, page), 'utf8')), [], page);
  }
  assert.deepEqual(missingFooterLinks(`<a href="${IMPRINT}">in the body</a><footer><a href="privacy.html">p</a></footer>`), [IMPRINT]);
  assert.deepEqual(missingFooterLinks(`<footer><a href="${IMPRINT}extra">x</a><a href="privacy.html">p</a></footer>`), [IMPRINT]);
});
