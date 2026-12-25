#!/usr/bin/env node
// The release check of the demo page (#1211): fails while a placeholder for a text the owner has to supply is left in a page of
// the built folder, and names each one. It is not part of `build.sh`: the normal build works with placeholders. Run it on the
// folder that is to be published. Node 24+. Provisional.
// usage: node apps/demo/check-release.mjs [folder]        (default: apps/demo/generated)
import {existsSync, readdirSync, readFileSync} from 'node:fs';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

export const REQUIRED_PAGES = ['imprint.html', 'privacy.html'];

/** The names of the placeholders left in an HTML text: its `data-placeholder` attributes, and `(unnamed)` for marker text without one. */
export function placeholders(html) {
  const named = [...html.matchAll(/data-placeholder="([^"]*)"/g)].map(m => m[1]);
  const marked = [...html.matchAll(/TO BE SUPPLIED/g)].length;
  return [...named, ...Array(Math.max(0, marked - named.length)).fill('(unnamed)')];
}

/** What keeps a folder from being released, one line each; empty when nothing does. */
export function releaseProblems(folder) {
  if (!existsSync(folder)) return [`${folder} is missing: run \`sh apps/demo/build.sh\` first`];
  const pages = readdirSync(folder).filter(f => f.endsWith('.html')).sort();
  return [
    ...REQUIRED_PAGES.filter(p => !pages.includes(p)).map(p => `${p}: the page is missing`),
    ...pages.flatMap(p => placeholders(readFileSync(join(folder, p), 'utf8')).map(name => `${p}: placeholder ${name}`)),
  ];
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const problems = releaseProblems(process.argv[2] ?? join(import.meta.dirname, 'generated'));
  for (const p of problems) console.log(`FAIL ${p}`);
  console.log(problems.length ? `release check failed: ${problems.length} problem(s)` : 'release check passed: no placeholder left');
  if (problems.length) process.exit(1);
}
