#!/usr/bin/env node
// Fetches the small knowledge-graph extract of the demo page's hero image from Wikidata (CC0) and writes it as an Arqlet graph:
//   node apps/demo/fetch-wikidata.mjs apps/demo/data/wikidata-physicists.json
// Run by hand when the extract is to be renewed; the result is committed with its record in datasets.json (source, query,
// retrieval date, licence, SHA-256, counts). The build never fetches. Needs network and Node 24+. Provisional (ADR 0047).
//
// The extract: the doctoral-advisor relation (property P184, edge from the doctoral student to the advisor) among the people in the
// academic family of Arnold Sommerfeld (Q77078): him and everyone who has him as an ancestor through P184, kept when the person
// and the advisor both have at least MIN_LINKS Wikipedia pages (a notability filter that keeps the extract small).
// The grouping into lines is ours, not Wikidata's: the edges are covered by chains (a student, their advisor, the advisor's
// advisor, and so on), longest first; each chain is one bus, drawn as one metro line, and a person on several chains is an
// interchange.
import {writeFileSync} from 'node:fs';

const MIN_LINKS = 30;
export const QUERY = `SELECT ?p ?pLabel ?a ?aLabel WHERE {
  ?p wdt:P184 ?a . ?a wdt:P184* wd:Q77078 .
  ?p wikibase:sitelinks ?n . ?a wikibase:sitelinks ?m . FILTER(?n > ${MIN_LINKS} && ?m > ${MIN_LINKS})
  SERVICE wikibase:label { bd:serviceParam wikibase:language "en". } }`;

const rows = (await (await fetch('https://query.wikidata.org/sparql?format=json&query=' + encodeURIComponent(QUERY),
  {headers: {'User-Agent': 'arqlet-demo-build/1.0 (https://github.com/intentweave/arqlet)', Accept: 'application/sparql-results+json'}})).json()).results.bindings;
const qid = uri => uri.value.split('/').pop();
const labels = new Map();
const pairs = new Map(); // "student>advisor" -> [student, advisor]
for (const r of rows) {
  labels.set(qid(r.p), r.pLabel.value); labels.set(qid(r.a), r.aLabel.value);
  pairs.set(`${qid(r.p)}>${qid(r.a)}`, [qid(r.p), qid(r.a)]);
}
// The largest connected family that contains Sommerfeld (a few notable branches are not connected to it by notable people).
const all = [...pairs.values()].sort((x, y) => (x.join() < y.join() ? -1 : 1));
const reach = new Set(['Q77078']);
for (let grew = true; grew;) { grew = false; for (const [p, a] of all) if (reach.has(a) && !reach.has(p)) { reach.add(p); grew = true; } }
const edgesAll = all.filter(([p, a]) => reach.has(p) && reach.has(a));

// Chains: from a student up through advisors, as long as the next edge is not yet covered; longest first, ties by ids.
const advisorsOf = new Map();
for (const [p, a] of edgesAll) advisorsOf.set(p, [...(advisorsOf.get(p) ?? []), a]);
const covered = new Set();
const key = (p, a) => `${p}>${a}`;
const longestFrom = (p, seen = new Set()) => {
  let best = [];
  for (const a of advisorsOf.get(p) ?? []) {
    if (covered.has(key(p, a)) || seen.has(a)) continue;
    const rest = longestFrom(a, new Set([...seen, p]));
    if (1 + rest.length > best.length) best = [[p, a], ...rest];
  }
  return best;
};
const lines = [];
for (;;) {
  let best = [];
  for (const p of [...advisorsOf.keys()].sort()) { const c = longestFrom(p); if (c.length > best.length) best = c; }
  if (!best.length) break;
  best.forEach(([p, a]) => covered.add(key(p, a)));
  lines.push(best);
}

const used = new Set(edgesAll.flat());
const nodes = [...used].sort().map(id => ({id: id.toLowerCase(), kind: 'person', label: labels.get(id), parentId: null}));
const edges = [];
const buses = [];
lines.forEach((chain, i) => {
  const first = edges.length;
  for (const [p, a] of chain) edges.push({id: `e${edges.length + 1}`, kind: 'doctoral advisor', source: p.toLowerCase(), target: a.toLowerCase()});
  buses.push({id: `line-${i + 1}`, label: `Line ${i + 1}: from ${labels.get(chain[0][0])} to ${labels.get(chain.at(-1)[1])}`, edges: edges.slice(first).map(e => e.id)});
});
const graph = {defaultDirection: 'auto', containerDirections: {}, nodes, edges, defaultStrategy: 'octilinear', defaultRouting: 'straight', buses};
const out = process.argv[2];
if (!out) throw Error('usage: node apps/demo/fetch-wikidata.mjs OUT.json');
writeFileSync(out, JSON.stringify(graph, null, 1) + '\n');
console.log(`${nodes.length} nodes, ${edges.length} edges, ${buses.length} lines; retrieved ${new Date().toISOString().slice(0, 10)}`);
