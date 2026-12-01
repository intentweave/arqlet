// A snapshot store shared by pods (provisional, #279): records by source id and revision, so a new or restarted pod starts its
// sources from the stored snapshot instead of importing them (`withSharedSnapshots` below gives it to the source cache as
// `loadSnapshot` and `saveSnapshot`). The interface is two methods, so Redis, an object store or a database table implement it:
//
//   get(sourceId, {revision?})        -> {revision, record} | null     the newest record, or exactly that revision
//   put(sourceId, revision, record)   -> {stored, revision}            stored: false where a newer revision is already there
//
// Rules a store keeps (a Redis version does the check and the write in one script, an object store with a conditional write on
// a pointer object, a table with `INSERT ... ON CONFLICT ... WHERE revision < EXCLUDED.revision`):
// - revisions are whole numbers and only grow: a put of an older revision never replaces a newer one (a pod that was slow, or
//   restored from an old queue, cannot roll the store back); a put of the same revision is idempotent;
// - a reader never sees half a record;
// - nothing is guessed: `get` returns what was put, and the cache decides what to do with it (it applies a newer database
//   revision by `diff`, refuses a record that is ahead of the database, and imports where the record does not fit).
import {mkdirSync, readdirSync, renameSync, rmSync} from 'node:fs';
import {readFile, writeFile} from 'node:fs/promises';
import {randomUUID} from 'node:crypto';
import {join} from 'node:path';
import {gunzipSync, gzipSync} from 'node:zlib';

const whole = revision => {
  if (!Number.isSafeInteger(revision) || revision < 0) throw TypeError(`Not a revision the shared store can order: ${JSON.stringify(revision)}`);
  return revision;
};

/** In memory (tests, one process). Records are copied in and out, so a caller cannot change what is stored. */
export function createMemorySnapshotStore() {
  const held = new Map();
  return {
    async get(sourceId, {revision} = {}) {
      const entry = held.get(sourceId);
      if (!entry || (revision !== undefined && entry.revision !== revision)) return null;
      return {revision: entry.revision, record: structuredClone(entry.record)};
    },
    // No await between the check and the write: the decision is atomic in one process.
    async put(sourceId, revision, record) {
      whole(revision);
      const entry = held.get(sourceId);
      if (entry && entry.revision > revision) return {stored: false, revision: entry.revision};
      held.set(sourceId, {revision, record: structuredClone(record)});
      return {stored: true, revision};
    },
  };
}

/**
 * On a folder every pod can reach (a shared volume): `<folder>/<sourceId>/rev-<16 digits>.json.gz`, one gzip file per revision,
 * written to a temporary name and renamed. Nothing is ever overwritten with older data, also when two pods put at the same time:
 * revisions are separate files, `get` takes the highest, and a put of a lower revision that lost the race is removed by the
 * next sweep. A rename is atomic on a local or POSIX shared volume; check it on a network file system before relying on it.
 */
export function createFileSnapshotStore(folder) {
  const check = sourceId => {
    if (typeof sourceId !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(sourceId)) throw Error(`Not a usable source id for a file: ${JSON.stringify(sourceId)}`);
    return sourceId;
  };
  const dir = sourceId => join(folder, check(sourceId));
  const name = revision => `rev-${String(revision).padStart(16, '0')}.json.gz`;
  const revisions = sourceId => {
    try {
      return readdirSync(dir(sourceId)).map(f => /^rev-(\d{16})\.json\.gz$/.exec(f)).filter(Boolean).map(m => Number(m[1])).sort((a, b) => a - b);
    } catch (error) {
      if (error.code === 'ENOENT') return [];
      throw error;
    }
  };
  const read = async (sourceId, revision) => {
    try {
      return {revision, record: JSON.parse(gunzipSync(await readFile(join(dir(sourceId), name(revision)))).toString('utf8'))};
    } catch (error) {
      if (error.code === 'ENOENT') return null;   // swept between the listing and the read: the caller asks again
      throw error;
    }
  };
  return {
    async get(sourceId, {revision} = {}) {
      if (revision !== undefined) return read(sourceId, whole(revision));
      // The newest that reads; one swept in between is replaced by the next newest.
      for (let tries = 0; tries < 5; tries++) {
        const list = revisions(sourceId);
        if (list.length === 0) return null;
        const hit = await read(sourceId, list[list.length - 1]);
        if (hit) return hit;
      }
      return null;
    },
    async put(sourceId, revision, record) {
      whole(revision);
      const newest = revisions(sourceId).at(-1);
      if (newest !== undefined && newest > revision) return {stored: false, revision: newest};
      mkdirSync(dir(sourceId), {recursive: true});
      const target = join(dir(sourceId), name(revision));
      const temporary = `${target}.${process.pid}.${randomUUID()}.tmp`;
      await writeFile(temporary, gzipSync(Buffer.from(JSON.stringify(record)), {level: 6}));
      renameSync(temporary, target);
      // Sweep what is older than the newest there is now (also our own put, if another pod was ahead by now).
      const list = revisions(sourceId);
      const top = list[list.length - 1];
      for (const old of list.slice(0, -1)) rmSync(join(dir(sourceId), name(old)), {force: true});
      return top === revision ? {stored: true, revision} : {stored: false, revision: top};
    },
  };
}

/**
 * A GraphSource with `loadSnapshot` and `saveSnapshot` over the shared store.
 * `exact: true` uses only a record of the database's latest revision (one `latestRevision` read) and imports otherwise; by
 * default an older record is used and the cache catches up by `diff`, which is cheaper than an import where the change is small.
 * A record that is ahead of the database is refused by the cache either way (`rejected.ahead`), and a record whose own revision
 * is not the one the store filed it under is not used.
 */
export function withSharedSnapshots(source, store, {exact = false} = {}) {
  return {
    ...source,
    async loadSnapshot(sourceId) {
      const hit = await store.get(sourceId);
      if (!hit || hit.record?.revision !== hit.revision) return null;
      if (exact && (await source.latestRevision(sourceId)) !== hit.revision) return null;
      return hit.record;
    },
    // A put that loses to a newer record is not an error: the store already holds something better.
    async saveSnapshot(sourceId, record) { await store.put(sourceId, record.revision, record); },
  };
}
