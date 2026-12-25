#!/usr/bin/env node
// Opt-in check of the external links of the built demo page (ADR 0047, section 7). Lists every external link of the built HTML files
// and of the documents the tour names (they link into the repository on GitHub), asks each server once, and reports the ones that
// fail. It needs the network, so `build.sh` and the tests never run it; it exits 0 whatever it finds, unless `--strict` is given
// (then 1 when a link failed). Node 24+. Run `sh apps/demo/build.sh` first. Provisional.
// usage: node apps/demo/check-links.mjs [--strict]
import {existsSync, readdirSync, readFileSync} from 'node:fs';
import {join} from 'node:path';

const here = import.meta.dirname;

/** The external (http or https) links of an HTML text, from `href` and `src` attributes only, once each, without fragment. */
export function extractLinks(html) {
  const found = new Set();
  for (const m of html.matchAll(/\b(?:href|src)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
    const url = m[1] ?? m[2];
    if (/^https?:\/\//i.test(url)) found.add(url.split('#')[0]);
  }
  return [...found];
}

/** The links every page of the demo carries in its footer (#1211). */
export const IMPRINT = 'https://engtwin.dev/imprint/';
export const FOOTER_LINKS = [IMPRINT, 'privacy.html'];

/** Those of `FOOTER_LINKS` that the footer of an HTML text does not link. */
export function missingFooterLinks(html) {
  const footer = [...html.matchAll(/<footer\b[\s\S]*?<\/footer>/g)].map(m => m[0]).join('');
  return FOOTER_LINKS.filter(page => !footer.includes(`href="${page}"`));
}

/** The links the tour's documents make: `base` (the page's `GITHUB` constant) plus each step's `doc`, once each. */
export function tourLinks(tour, base) {
  return [...new Set(tour.steps.map(s => base + s.doc))];
}

/** Asks every link once (HEAD, then GET where HEAD is refused). A 2xx or 3xx answer is good. Never throws. */
export async function checkAll(urls, {fetchImpl = fetch, timeoutMs = 15000} = {}) {
  const ask = async (url, method) => fetchImpl(url, {method, redirect: 'manual', signal: AbortSignal.timeout(timeoutMs), headers: {'user-agent': 'arqlet-demo-link-check'}});
  return Promise.all(urls.map(async url => {
    try {
      let response = await ask(url, 'HEAD');
      if (response.status === 403 || response.status === 405 || response.status === 501) response = await ask(url, 'GET');
      const ok = response.status >= 200 && response.status < 400;
      return {url, ok, status: response.status, ...(ok ? {} : {reason: `HTTP ${response.status}`})};
    } catch (error) {
      return {url, ok: false, reason: error?.cause?.code ?? error?.name ?? String(error)};
    }
  }));
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const dist = join(here, 'generated');
  if (!existsSync(join(dist, 'index.html'))) throw Error('apps/demo/generated is missing: run `sh apps/demo/build.sh` first');
  const links = new Set();
  const unlinked = [];
  for (const f of readdirSync(dist).filter(f => f.endsWith('.html'))) {
    const html = readFileSync(join(dist, f), 'utf8');
    for (const u of extractLinks(html)) links.add(u);
    for (const page of missingFooterLinks(html)) unlinked.push(`${f}: the footer has no link to ${page}`);
  }
  for (const line of unlinked) console.log(`FAIL ${line}`);
  const base = /const GITHUB = '([^']+)'/.exec(readFileSync(join(dist, 'demo.js'), 'utf8'))?.[1];
  if (!base) throw Error('demo.js has no GITHUB constant');
  for (const u of tourLinks(JSON.parse(readFileSync(join(dist, 'tour.json'), 'utf8')), base)) links.add(u);
  console.log(`${links.size} external links; asking each once (no result is a claim about the page, only about the network now)`);
  const results = await checkAll([...links]);
  for (const r of results) console.log(`${r.ok ? 'ok  ' : 'FAIL'} ${r.url}${r.ok ? '' : `  (${r.reason})`}`);
  const failed = results.filter(r => !r.ok);
  console.log(failed.length ? `${failed.length} of ${results.length} links failed` : `all ${results.length} links answered`);
  if ((failed.length || unlinked.length) && process.argv.includes('--strict')) process.exit(1);
}
