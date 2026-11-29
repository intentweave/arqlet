// A GraphSource (packages/engine-client/source-cache.d.ts) over the folder `generate.mjs` writes: one folder per source,
// `rev-NNNN.json` ({revision, graph}), `rev-NNNN.props.json` (properties of that revision) and `LATEST` (a number).
// A database adapter implements the same three methods with queries; see README.md.
import {readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';

const name = revision => `rev-${String(revision).padStart(4, '0')}`;
const json = async file => JSON.parse(await readFile(file, 'utf8'));

export function createFileSource(folder) {
  const latest = async sourceId => Number((await readFile(join(folder, sourceId, 'LATEST'), 'utf8')).trim());
  const reads = {latest: 0, structure: 0, properties: 0};
  return {
    reads,
    // Cheap: one small file (a database: a counter or `max(revision)`).
    async latestRevision(sourceId) {
      reads.latest++;
      return latest(sourceId);
    },
    // The structure of the latest revision, complete; properties are not loaded here (they arrive on demand).
    async loadRevision(sourceId) {
      reads.structure++;
      const revision = await latest(sourceId);
      return json(join(folder, sourceId, `${name(revision)}.json`));
    },
    // The properties `keys` of `ids` as of `revision`: a database would `SELECT key, value ... WHERE id = ANY($1)`.
    async loadProperties(sourceId, revision, ids, keys) {
      reads.properties++;
      const all = await json(join(folder, sourceId, `${name(revision)}.props.json`));
      // `keys: null` is a row demand: every key of those ids.
      const pick = (table = {}, list) => Object.fromEntries(list.filter(id => table[id]).map(id =>
        [id, Object.fromEntries((keys ?? Object.keys(table[id])).filter(k => k in table[id]).map(k => [k, table[id][k]]))]));
      return {nodes: pick(all.nodes, ids.nodes), edges: pick(all.edges, ids.edges)};
    },
    // The "writer": publishes a revision the way `generate.mjs` does (used by the example to simulate a new revision).
    async publish(sourceId, revision, graph, props = {}) {
      await writeFile(join(folder, sourceId, `${name(revision)}.json`), JSON.stringify({revision, graph}));
      await writeFile(join(folder, sourceId, `${name(revision)}.props.json`), JSON.stringify(props));
      await writeFile(join(folder, sourceId, 'LATEST'), `${revision}\n`);
    },
  };
}
