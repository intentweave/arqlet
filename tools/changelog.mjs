#!/usr/bin/env node
// Changelog fragments: each change writes its entry to its own file under `changes/unreleased/` instead of editing
// `CHANGELOG.md`, so parallel pull requests do not conflict there. At a release this tool moves the fragments into the
// *Unreleased* section of `CHANGELOG.md` and deletes them.
//
//   node tools/changelog.mjs           # collect: append every fragment to *Unreleased*, delete the files, and write the
//                                      # line "Engine version: unchanged" or "Engine version: x.y.z (records of earlier
//                                      # versions are refused)" from ENGINE_VERSION and the previous release tag
//   node tools/changelog.mjs --check   # only check the fragments (CI)
//
// A fragment is a Markdown file named `<issue>-<slug>.md` holding one or more list entries in the style of the changelog
// (each starts with `- `). Fragments are collected in the order of their issue number, then name.
import {readFileSync, readdirSync, rmSync, writeFileSync, existsSync} from 'node:fs';
import {join} from 'node:path';
import {currentEngineVersion, previousRelease, engineLine, withEngineLine} from './engine-version.mjs';

const NAME = /^(\d+)-[a-z0-9][a-z0-9.-]*\.md$/;

/** The fragments of `dir` in collection order, each `{file, text}`; throws on a misnamed or malformed fragment. */
export function readFragments(dir) {
  if (!existsSync(dir)) return [];
  const files = readdirSync(dir).filter(f => f !== '.gitkeep' && f !== 'README.md');
  const fragments = files.map(file => {
    const m = NAME.exec(file);
    if (!m) throw new Error(`changes/unreleased/${file}: name it <issue>-<slug>.md (lower case)`);
    const text = readFileSync(join(dir, file), 'utf8').trim();
    if (!text.startsWith('- ')) throw new Error(`changes/unreleased/${file}: an entry starts with "- "`);
    return {file, issue: Number(m[1]), text};
  });
  return fragments.sort((a, b) => a.issue - b.issue || (a.file < b.file ? -1 : 1));
}

/** `changelog` with `entries` appended at the end of its *Unreleased* section. */
export function collect(changelog, entries) {
  if (entries.length === 0) return changelog;
  const head = changelog.indexOf('\n## Unreleased\n');
  if (head < 0) throw new Error('CHANGELOG.md has no "## Unreleased" section');
  const start = head + '\n## Unreleased\n'.length;
  const next = changelog.indexOf('\n## ', start);
  const end = next < 0 ? changelog.length : next;
  const before = changelog.slice(0, end).replace(/\s+$/, '');
  const empty = changelog.slice(start, end).trim() === '';
  const added = `${before}${empty ? '\n\n' : '\n'}${entries.join('\n')}\n`;
  return next < 0 ? added : `${added}\n${changelog.slice(end + 1)}`;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const root = join(import.meta.dirname, '..');
  const dir = join(root, 'changes', 'unreleased');
  try {
    const fragments = readFragments(dir);
    if (process.argv.includes('--check')) {
      console.log(`${fragments.length} changelog fragment(s) ok`);
    } else {
      const path = join(root, 'CHANGELOG.md');
      // The engine version line of the release (#1130): from ENGINE_VERSION and the previous release's value.
      const previous = previousRelease(root);
      const collected = collect(readFileSync(path, 'utf8'), fragments.map(f => f.text));
      writeFileSync(path, previous?.engine ? withEngineLine(collected, engineLine(currentEngineVersion(root), previous.engine)) : collected);
      for (const f of fragments) rmSync(join(dir, f.file));
      console.log(`moved ${fragments.length} fragment(s) into CHANGELOG.md`);
    }
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}
