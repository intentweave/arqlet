// A store of snapshots for the source cache's warm start (provisional, #305): one gzip file per source,
// `<folder>/<sourceId>/snapshot.json.gz`, written atomically. A database adapter keeps the same bytes in a `bytea` column or an
// object store (key: source id; value: the compressed record); nothing else changes.
import {mkdirSync, renameSync} from 'node:fs';
import {readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {gunzipSync, gzipSync} from 'node:zlib';

export function createSnapshotStore(folder) {
  const file = sourceId => join(folder, sourceId, 'snapshot.json.gz');
  return {
    file,
    /** The record of the source, or null where there is none (a record that does not read is treated as absent by the cache). */
    async load(sourceId) {
      try {
        return JSON.parse(gunzipSync(await readFile(file(sourceId))).toString('utf8'));
      } catch (error) {
        if (error.code === 'ENOENT') return null;
        throw error;
      }
    },
    /** Compresses and writes the record; returns its stored and raw sizes. A reader never sees half a file (write, then rename). */
    async save(sourceId, record) {
      mkdirSync(join(folder, sourceId), {recursive: true});
      const raw = Buffer.from(JSON.stringify(record));
      // Level 6 (zlib's default): the snapshot is written once and read at every cold start (docs: benchmarks/results/warm-start-*).
      const packed = gzipSync(raw, {level: 6});
      const temporary = `${file(sourceId)}.${process.pid}.tmp`;
      await writeFile(temporary, packed);
      renameSync(temporary, file(sourceId));
      return {storedBytes: packed.length, rawBytes: raw.length};
    },
  };
}

/** A GraphSource with `loadSnapshot` and `saveSnapshot` added, over the store. */
export function withSnapshots(source, store) {
  return {
    ...source,
    loadSnapshot: sourceId => store.load(sourceId),
    saveSnapshot: async (sourceId, record) => { await store.save(sourceId, record); },
  };
}
