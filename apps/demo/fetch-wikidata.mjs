#!/usr/bin/env node
// Fetches the small knowledge-graph extract of the demo page's explorer from Wikidata (CC0) and writes it as an Arqlet graph:
//   node apps/demo/fetch-wikidata.mjs apps/demo/data/wikidata-physicists.json
//   node apps/demo/fetch-wikidata.mjs --queries > apps/demo/data/wikidata-queries.sparql   (the query texts)
// Run by hand when the extract is to be renewed; the result is committed with its record in datasets.json (source, queries,
// retrieval date, licence, SHA-256, counts). The build never fetches. Needs network and Node 24+. Provisional (ADR 0047).
//
// The extract. People: everyone who has Arnold Sommerfeld (Q77078) as an ancestor through the doctoral-advisor property (P184, the
// academic family of Sommerfeld) and more than MIN_LINKS Wikipedia pages (a notability filter that keeps the extract small).
// Relations among them and to other entities, each an edge of its own kind, direction as in the Wikidata statement
// (subject to object):
//   doctoral advisor  P184  person -> person   (doctoral student to advisor)
//   influenced by     P737  person -> person   (the influencer may be outside the family; kept when it has more than MIN_LINKS pages)
//   employer          P108  person -> institution
//   educated at       P69   person -> institution
//   award received    P166  person -> award
//   field of work     P101  person -> field
//   notable work      P800  person -> work
//   discovered by     P61   discovery -> person (the property is "discoverer or inventor")
// Institutions, awards and fields are kept when at least MIN_SHARED[kind] people of the set are linked to them (an entity that
// connects nobody to anybody says nothing about the people); works and discoveries are kept for every person, at most MAX_ITEMS per person
// and kind (those with the most Wikipedia pages). People without any kept edge to another person are left out. Labels are English.
// Nothing here is drawn or grouped by hand: the node kinds are `person`, `institution`, `award`, `field`, `work`, `discovery`.
// The metro lines of the "Lineages" view are not Wikidata's either: the advisor edges are covered by chains (a student, their
// advisor, the advisor's advisor, and so on), longest first; each chain is a bus (`buses`), which the engine draws as one line.
import {readFileSync, writeFileSync} from 'node:fs';

export const MIN_LINKS = 25;
export const MIN_SHARED = {institution: 2, field: 2, award: 4};
export const MAX_ITEMS = 2;
const ENDPOINT = 'https://query.wikidata.org/sparql';
const UA = 'arqlet-demo-build/1.0 (https://github.com/intentweave/arqlet)';

/** The queries, as sent (`VALUES` lists the person ids found by the first one). */
export const QUERY_PEOPLE = `SELECT DISTINCT ?p ?pLabel ?n WHERE {
  ?p wdt:P184* wd:Q77078 . ?p wikibase:sitelinks ?n . FILTER(?n > ${MIN_LINKS})
  SERVICE wikibase:label { bd:serviceParam wikibase:language "en". } }`;
const RELATIONS = {
  'doctoral advisor': {property: 'P184', between: 'people'},
  'influenced by': {property: 'P737', to: 'person'},
  'employer': {property: 'P108', to: 'institution'},
  'educated at': {property: 'P69', to: 'institution'},
  'award received': {property: 'P166', to: 'award'},
  'field of work': {property: 'P101', to: 'field'},
  'notable work': {property: 'P800', to: 'work'},
  'discovered by': {property: 'P61', to: 'discovery', inverse: true},
};
export const queryFor = (kind, ids) => {
  const {property, between, inverse} = RELATIONS[kind];
  const values = `VALUES ?p { ${ids.map(i => 'wd:' + i).join(' ')} }`;
  if (between) return `SELECT DISTINCT ?p ?t WHERE { ${values} ?p wdt:${property} ?t . ${values.replace('?p', '?t')} }`;
  const pattern = inverse ? `?t wdt:${property} ?p` : `?p wdt:${property} ?t`;
  return `SELECT DISTINCT ?p ?t ?tLabel ?n WHERE { ${values} ${pattern} . ?t wikibase:sitelinks ?n .
  SERVICE wikibase:label { bd:serviceParam wikibase:language "en". } }`;
};

/** The years of birth (P569) and death (P570) of the people of an extract, in batches of ids. Written beside the extract, which stays as it is. */
export const queryYears = ids => `SELECT ?p ?b ?d WHERE { VALUES ?p { ${ids.map(i => 'wd:' + i).join(' ')} } OPTIONAL { ?p wdt:P569 ?b } OPTIONAL { ?p wdt:P570 ?d } }`;
const yearOf = b => (b ? Number(/^(-?\d+)-/.exec(b.value)?.[1]) : undefined);

const sparql = async query => {
  for (let attempt = 1; ; attempt++) {
    const response = await fetch(`${ENDPOINT}?format=json&query=${encodeURIComponent(query)}`, {headers: {'User-Agent': UA, Accept: 'application/sparql-results+json'}});
    if (response.ok) return (await response.json()).results.bindings;
    if (attempt === 4) throw Error(`WDQS answered ${response.status}`);
    await new Promise(r => setTimeout(r, 2000 * attempt));
  }
};
const qid = b => b.value.split('/').pop();

if (process.argv[1] === import.meta.filename && process.argv[2] === '--years') {
  // node apps/demo/fetch-wikidata.mjs --years EXTRACT.json OUT.json: {"born": {id: year}, "died": {id: year}} for the extract's people.
  const [, , , inFile, outFile] = process.argv;
  if (!inFile || !outFile) throw Error('usage: node apps/demo/fetch-wikidata.mjs --years EXTRACT.json OUT.json');
  const ids = JSON.parse(readFileSync(inFile, 'utf8')).nodes.filter(n => n.kind === 'person').map(n => n.id.toUpperCase());
  const born = {}, died = {};
  for (let i = 0; i < ids.length; i += 60) {
    for (const r of await sparql(queryYears(ids.slice(i, i + 60)))) {
      const id = qid(r.p).toLowerCase();
      // A person with several statements keeps the earliest year (a rare conflict in the source; not resolved here).
      const b = yearOf(r.b), d = yearOf(r.d);
      if (b !== undefined && !(id in born && born[id] <= b)) born[id] = b;
      if (d !== undefined && !(id in died && died[id] <= d)) died[id] = d;
    }
  }
  const sorted = o => Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)));
  writeFileSync(outFile, JSON.stringify({born: sorted(born), died: sorted(died)}, null, 1) + '\n');
  console.log(JSON.stringify({retrieved: new Date().toISOString().slice(0, 10), people: ids.length, born: Object.keys(born).length, died: Object.keys(died).length}));
} else if (process.argv[1] === import.meta.filename && process.argv[2] === '--queries') {
  // The query texts, with a placeholder for the person ids (the file apps/demo/data/wikidata-queries.sparql is made by this).
  const ids = ['Q1', 'Q2'];
  const parts = ['# Query 1 finds the people; in the others, VALUES lists all of their ids (Q1 Q2 stand for them).', `# 1. the people\n${QUERY_PEOPLE}`, ...Object.keys(RELATIONS).map(k => `# ${RELATIONS[k].property} ${k}\n${queryFor(k, ids)}`), `# P569 date of birth and P570 date of death (the --years file wikidata-physicists-years.json)\n${queryYears(ids)}`];
  console.log(parts.join('\n\n'));
} else if (process.argv[1] === import.meta.filename) {
  const out = process.argv[2];
  if (!out) throw Error('usage: node apps/demo/fetch-wikidata.mjs OUT.json');
  const people = new Map(); // id -> {label, links}
  for (const r of await sparql(QUERY_PEOPLE)) people.set(qid(r.p), {label: r.pLabel.value, links: Number(r.n.value)});
  const ids = [...people.keys()].sort();
  const family = new Set(ids);

  const raw = []; // {kind, p, t}
  const targets = new Map(); // id -> {label, links, kind}
  for (const [kind, spec] of Object.entries(RELATIONS)) {
    for (const r of await sparql(queryFor(kind, ids))) {
      raw.push({kind, p: qid(r.p), t: qid(r.t)});
      if (spec.to === 'person') { if (Number(r.n.value) > MIN_LINKS) people.set(qid(r.t), {label: r.tLabel.value, links: Number(r.n.value)}); }
      else if (spec.to) targets.set(qid(r.t), {label: r.tLabel.value, links: Number(r.n.value), kind: spec.to});
    }
  }
  // Which targets stay.
  const linkedBy = new Map();
  for (const e of raw) if (targets.has(e.t)) linkedBy.set(e.t, new Set([...(linkedBy.get(e.t) ?? []), e.p]));
  const keep = new Set();
  for (const [t, who] of linkedBy) if (['institution', 'award', 'field'].includes(targets.get(t).kind) && who.size >= MIN_SHARED[targets.get(t).kind]) keep.add(t);
  for (const p of family) for (const kind of ['work', 'discovery']) {
    const mine = [...new Set(raw.filter(e => e.p === p && targets.get(e.t)?.kind === kind).map(e => e.t))]
      .sort((a, b) => targets.get(b).links - targets.get(a).links || (a < b ? -1 : 1)).slice(0, MAX_ITEMS);
    mine.forEach(t => keep.add(t));
  }
  const edgesAll = raw.filter(e => (people.has(e.t) || keep.has(e.t)) && e.p !== e.t)
    .sort((a, b) => (a.kind + a.p + a.t < b.kind + b.p + b.t ? -1 : 1));
  // People kept: those with an advisor or influence edge to another person (the family and its influences).
  const connected = new Set();
  for (const e of edgesAll) if (people.has(e.t)) { connected.add(e.p); connected.add(e.t); }
  const edgesKept = edgesAll.filter(e => connected.has(e.p));
  const used = new Set(edgesKept.flatMap(e => [e.p, e.t]));
  const nodes = [...used].sort().map(id => ({id: id.toLowerCase(), kind: people.has(id) ? 'person' : targets.get(id).kind,
    label: people.get(id)?.label ?? targets.get(id).label, parentId: null}));
  const edges = edgesKept.map((e, i) => ({id: `e${i + 1}`, kind: e.kind, source: e.p.toLowerCase(), target: e.t.toLowerCase()}));

  // Lines for the lineage view: chains over the advisor edges, longest first.
  const advisor = edges.filter(e => e.kind === 'doctoral advisor');
  const advisorsOf = new Map();
  for (const e of advisor) advisorsOf.set(e.source, [...(advisorsOf.get(e.source) ?? []), e]);
  const covered = new Set();
  const longestFrom = (p, seen = new Set()) => {
    let best = [];
    for (const e of advisorsOf.get(p) ?? []) {
      if (covered.has(e.id) || seen.has(e.target)) continue;
      const rest = longestFrom(e.target, new Set([...seen, p]));
      if (1 + rest.length > best.length) best = [e, ...rest];
    }
    return best;
  };
  const buses = [];
  for (;;) {
    let best = [];
    for (const p of [...advisorsOf.keys()].sort()) { const c = longestFrom(p); if (c.length > best.length) best = c; }
    if (!best.length) break;
    best.forEach(e => covered.add(e.id));
    const label = id => nodes.find(n => n.id === id).label;
    buses.push({id: `line-${buses.length + 1}`, label: `Line ${buses.length + 1}: from ${label(best[0].source)} to ${label(best.at(-1).target)}`, edges: best.map(e => e.id)});
  }
  const graph = {defaultDirection: 'auto', containerDirections: {}, nodes, edges, buses};
  writeFileSync(out, JSON.stringify(graph, null, 1) + '\n');
  const count = (list, f) => Object.fromEntries([...new Set(list.map(f))].sort().map(k => [k, list.filter(x => f(x) === k).length]));
  console.log(JSON.stringify({retrieved: new Date().toISOString().slice(0, 10), nodes: nodes.length, edges: edges.length, buses: buses.length,
    nodeKinds: count(nodes, n => n.kind), edgeKinds: count(edges, e => e.kind)}));
}
