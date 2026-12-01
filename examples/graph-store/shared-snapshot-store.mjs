// A snapshot store shared by pods (provisional, #279): records by source id and revision, so a new or restarted pod starts its
// sources from the stored snapshot instead of importing them (`withSharedSnapshots` below gives it to the source cache as
// `loadSnapshot` and `saveSnapshot`). The interface is two methods, so Redis, an object store or a database table implement it:
//
//   get(sourceId, {revision?})        -> {revision, record} | null     the newest record, or exactly that revision
//   put(sourceId, revision, record, {replaceNewer?}) -> {stored, revision}   stored: false where a newer revision is already there
//   reset(sourceId)                   -> void                          forgets the source's records (recovery, below)
//
// Rules a store keeps (a Redis version does the check and the write in one script, an object store with a conditional write on
// a pointer object, a table with `INSERT ... ON CONFLICT ... WHERE revision < EXCLUDED.revision`):
// - revisions are whole numbers and only grow: a put of an older revision never replaces a newer one (a pod that was slow, or
//   restored from an old queue, cannot roll the store back); a put of the same revision is idempotent;
// - a reader never sees half a record;
// - nothing is guessed: `get` returns what was put, and the cache decides what to do with it (it applies a newer database
//   revision by `diff`, refuses a record that is ahead of the database, and imports where the record does not fit).
import {mkdirSync, readdirSync, renameSync, rmSync, statSync} from 'node:fs';
import {open, readFile} from 'node:fs/promises';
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
    async put(sourceId, revision, record, {replaceNewer = false} = {}) {
      whole(revision);
      const entry = held.get(sourceId);
      if (!replaceNewer && entry && entry.revision > revision) return {stored: false, revision: entry.revision};
      held.set(sourceId, {revision, record: structuredClone(record)});
      return {stored: true, revision};
    },
    async reset(sourceId) { held.delete(sourceId); },
  };
}

/**
 * On a folder every pod can reach (a shared volume): `<folder>/s-<hex of the UTF-8 source id>/rev-<16 digits>.json.gz`, one gzip
 * file per revision holding `{sourceId, revision, record}`, written to a temporary name, fsynced and renamed. The directory name is
 * the hex of the id, so case-insensitive file systems and reserved names (CON, NUL, ...) cannot map two sources to one place; a file
 * whose `sourceId` is not the one asked for is not used. Nothing is overwritten with older data, also when two pods put at the
 * same time: revisions are separate files, `get` takes the newest that reads (a truncated or corrupt newest file falls back to
 * the next older one), and older files are swept only after the new one is on disk. Temporary files older than an hour (a pod
 * that died mid-write) are removed by the next put. A rename is atomic on a local or POSIX shared volume; check it on a network
 * file system before relying on it.
 * `put(..., {replaceNewer: true})` and `reset(sourceId)` are the recovery after the database was restored to a lower revision.
 */
export function createFileSnapshotStore(folder, {staleTemporaryMs = 3_600_000} = {}) {
  const dir = sourceId => {
    if (typeof sourceId !== 'string' || sourceId === '') throw Error(`Not a usable source id: ${JSON.stringify(sourceId)}`);
    const hex = Buffer.from(sourceId, 'utf8').toString('hex');
    if (hex.length > 240) throw Error('Source id too long for a directory name (120 bytes)');
    return join(folder, `s-${hex}`);
  };
  const name = revision => `rev-${String(revision).padStart(16, '0')}.json.gz`;
  const revisions = sourceId => {
    try {
      return readdirSync(dir(sourceId)).map(f => /^rev-(\d{16})\.json\.gz$/.exec(f)).filter(Boolean).map(m => Number(m[1])).sort((a, b) => a - b);
    } catch (error) {
      if (error.code === 'ENOENT') return [];
      throw error;
    }
  };
  // The record of a revision, or null where the file is gone, truncated, not JSON or filed for another source.
  const read = async (sourceId, revision) => {
    try {
      const entry = JSON.parse(gunzipSync(await readFile(join(dir(sourceId), name(revision)))).toString('utf8'));
      if (entry?.sourceId !== sourceId || entry.revision !== revision || !entry.record) return null;
      return {revision, record: entry.record};
    } catch {
      return null;
    }
  };
  const sweepTemporary = sourceId => {
    for (const f of readdirSync(dir(sourceId))) {
      if (!f.endsWith('.tmp')) continue;
      try { if (Date.now() - statSync(join(dir(sourceId), f)).mtimeMs > staleTemporaryMs) rmSync(join(dir(sourceId), f), {force: true}); } catch { /* gone */ }
    }
  };
  return {
    async get(sourceId, {revision} = {}) {
      if (revision !== undefined) return read(sourceId, whole(revision));
      for (const candidate of revisions(sourceId).reverse()) {
        const hit = await read(sourceId, candidate);
        if (hit) return hit;
      }
      return null;
    },
    async put(sourceId, revision, record, {replaceNewer = false} = {}) {
      whole(revision);
      const newest = revisions(sourceId).at(-1);
      if (!replaceNewer && newest !== undefined && newest > revision) return {stored: false, revision: newest};
      mkdirSync(dir(sourceId), {recursive: true});
      const target = join(dir(sourceId), name(revision));
      const temporary = `${target}.${process.pid}.${randomUUID()}.tmp`;
      const handle = await open(temporary, 'w');
      try {
        await handle.writeFile(gzipSync(Buffer.from(JSON.stringify({sourceId, revision, record})), {level: 6}));
        await handle.sync();
      } finally {
        await handle.close();
      }
      renameSync(temporary, target);
      sweepTemporary(sourceId);
      // Older files go only now that ours is complete. With replaceNewer, the newer ones go instead.
      const list = revisions(sourceId);
      for (const other of list) {
        if (replaceNewer ? other > revision : other < list[list.length - 1]) rmSync(join(dir(sourceId), name(other)), {force: true});
      }
      const top = revisions(sourceId).at(-1);
      return top === revision ? {stored: true, revision} : {stored: false, revision: top};
    },
    /** Forgets every record of the source (after the database was restored to a lower revision); the next start imports. */
    async reset(sourceId) { rmSync(dir(sourceId), {recursive: true, force: true}); },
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
    // A put refused for a newer record is thrown, so the cache counts a save failure (`stats().snapshots.saveFailures`) and does
    // not report the record as stored. After a database restore to a lower revision the store is stuck at the higher one until
    // the host calls `store.reset(sourceId)` (or puts with `replaceNewer: true`); see the integration guide.
    async saveSnapshot(sourceId, record) {
      const result = await store.put(sourceId, record.revision, record);
      if (!result.stored) throw Object.assign(Error(`snapshot of revision ${record.revision} refused: the store holds revision ${result.revision}`), {code: 'refused', stored: result.revision});
    },
  };
}
