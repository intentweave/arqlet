// Engine version rule (#1130): `ENGINE_VERSION` (crates/model) is what a snapshot record carries and what every operation
// that takes a snapshot demands exactly. It is raised when a release changes the default output (the stored records of
// earlier versions are then refused), and a release says in its changelog which of the two it is.
//
// "The default output changed" is a flag, not a guess: a changelog entry (a fragment in changes/unreleased/, later the
// release's section of CHANGELOG.md) contains the sentence `Default output changed.` (DEFAULT_OUTPUT_MARKER). A change that
// moves the default fingerprints (CLAUDE.md, Layout options) writes it in its fragment.
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';

export const DEFAULT_OUTPUT_MARKER = 'Default output changed.';
const ENGINE_RE = /pub const ENGINE_VERSION: &str = "([^"]+)";/;
const LINE_RE = /^Engine version: .*$/m;

/** The `ENGINE_VERSION` in the text of crates/model/src/lib.rs, or null. */
export const engineVersionIn = text => ENGINE_RE.exec(text)?.[1] ?? null;

/** The changelog line of a release: `engine` is its `ENGINE_VERSION`, `previous` the one of the previous release. */
export const engineLine = (engine, previous) => engine === previous
  ? 'Engine version: unchanged'
  : `Engine version: ${engine} (records of earlier versions are refused)`;

/** `{tag, engine}` of the newest `v*` tag other than `v<except>`, from git; null when there is none or git fails. */
export function previousRelease(root, except = null) {
  try {
    const git = (...args) => execFileSync('git', args, {cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore']});
    const tag = git('tag', '--list', 'v*', '--sort=-v:refname').split('\n').map(t => t.trim()).filter(Boolean).find(t => t !== `v${except}`);
    return tag ? {tag, engine: engineVersionIn(git('show', `${tag}:crates/model/src/lib.rs`))} : null;
  } catch { return null; }
}

/** The ENGINE_VERSION of the working tree at `root`. */
export const currentEngineVersion = root => engineVersionIn(readFileSync(join(root, 'crates/model/src/lib.rs'), 'utf8'));

/**
 * The problems of the engine version for a release: `engine` (ENGINE_VERSION), `version` (the release; null for an
 * unreleased tree), `previous` ({tag, engine} or null) and `text` (the release's notes: its CHANGELOG section, or the
 * fragments). With `version` null the changelog line is not demanded (it is written at release time).
 */
export function engineProblems({engine, version, previous, text}) {
  const problems = [];
  if (!engine) return ['crates/model/src/lib.rs: no ENGINE_VERSION'];
  if (!previous?.engine) return problems; // nothing to compare with (no earlier release tag)
  const raised = engine !== previous.engine;
  if (!raised && text.includes(DEFAULT_OUTPUT_MARKER)) {
    problems.push(`the default output changed since ${previous.tag} ("${DEFAULT_OUTPUT_MARKER}" in the changelog) but ENGINE_VERSION is still ${engine}: raise it to the release version (crates/model/src/lib.rs), or records of the old version are read by an engine that writes other output`);
  }
  if (raised && version && engine !== version) {
    problems.push(`ENGINE_VERSION ${engine} differs from ${previous.tag}'s ${previous.engine} but is not the release version ${version}: a raised engine version is the version of the release that raised it`);
  }
  if (version) {
    const line = LINE_RE.exec(text)?.[0];
    const want = engineLine(engine, previous.engine);
    if (!line) problems.push(`CHANGELOG.md ${version}: no line "${want}" (node tools/changelog.mjs writes it)`);
    else if (line !== want) problems.push(`CHANGELOG.md ${version}: "${line}", expected "${want}"`);
  }
  return problems;
}

/** `changelog` with the line `line` at the end of its *Unreleased* section, replacing an earlier `Engine version:` line. */
export function withEngineLine(changelog, line) {
  const head = changelog.indexOf('\n## Unreleased\n');
  if (head < 0) throw new Error('CHANGELOG.md has no "## Unreleased" section');
  const start = head + '\n## Unreleased\n'.length;
  const next = changelog.indexOf('\n## ', start);
  const end = next < 0 ? changelog.length : next;
  const body = changelog.slice(start, end).replace(/\n*^Engine version: .*$\n*/m, '\n').replace(/\s+$/, '');
  const added = `${changelog.slice(0, start)}${body === '' ? '\n' : body + '\n\n'}${line}\n`;
  return next < 0 ? added : `${added}\n${changelog.slice(end + 1)}`;
}
