// The record a host stores for a warm start of the source cache (provisional, #305): a whole snapshot of a session with the
// revision of the source it was made from and what a cold start checks against. Pure: no I/O; the host compresses and
// stores it (see docs/integration-guide.md, "Warm start from a stored snapshot").

/**
 * Makes the record of a resident session (`createSession(engine, {resident: true})`, imported from the source's
 * `revision`): `{revision, snapshot, content?, sequence?, options?, limit?, bytes, digest?}`. `options` and `limit` are the ones the
 * session was imported with (the cache starts from the record only when its own `importOptions` and `importLimit` are the
 * same). `content` and `sequence` are the session's loaded properties (with their revision and marks) and
 * its change log's number, so a cold start equals this session, also for a source whose revisions carry their properties
 * (`payload`). The content is left out where it is empty. `digest: false` leaves the digest of the source graph out (then a cold start cannot verify it).
 * `digest` proves that the record is intact, not that it matches the database: only `revision` ties it to the source.
 * A layout the session deferred is made first (`exportSnapshot` does).
 *
 * Provisional (#827): `binary: true` makes the record of the binary file (ADR 0046) instead: `{revision, binary, options?, limit?,
 * bytes?, digest?}`, `binary` a `Uint8Array` that holds the snapshot, the content and the change log's number (so the record has no
 * `snapshot`, `content` or `sequence`); the cache loads it about 20 times faster than the JSON snapshot and without its parse heap.
 * `pending: true` (with `binary`) leaves a pending first layout pending: the record is made without the layout (which costs seconds and
 * gigabytes at the default view limit), holds the source graph and the state, and the session that is started from it lays out on
 * first use. A session whose layout is pending for another reason (patches since) is laid out first, as `exportSnapshot` does. The
 * record of a pending file has no `bytes` (the size of the session once laid out is not known): the cache measures it after the load.
 */
export async function createSnapshotRecord(session, {revision, options, limit, digest = true, binary = false, pending = false} = {}) {
  if (revision === undefined) throw TypeError('createSnapshotRecord needs the revision of the source');
  if (pending && !binary) throw TypeError('createSnapshotRecord: pending needs binary');
  if (binary) {
    const exported = await session.exportBinary({...(pending ? {layout: 'pending'} : {})});
    if (!exported?.ok) throw Error(exported?.error ?? 'The session has no snapshot file');
    const made = {revision, binary: exported.file};
    if (options) made.options = options;
    if (limit !== undefined) made.limit = limit;
    if (!exported.layoutPending) {
      const memory = await session.memory();
      if (memory?.ok) made.bytes = memory.total;
    }
    if (digest) {
      if (exported.digest !== undefined) made.digest = exported.digest;
      else {
        const answer = await session.apply({op: 'digest'});
        if (answer?.ok) made.digest = answer.digest;
      }
    }
    return made;
  }
  const snapshot = await session.exportSnapshot();
  if (!snapshot) throw Error('The session has no snapshot');
  const record = {revision, snapshot};
  const content = await session.content();
  if (content?.ok) {
    const {ok, sequence, ...held} = content;
    const empty = !Object.keys(held.nodes ?? {}).length && !Object.keys(held.edges ?? {}).length && !held.loaded;
    if (!empty) record.content = held;
    if (sequence !== undefined) record.sequence = sequence;
  }
  if (options) record.options = options;
  if (limit !== undefined) record.limit = limit;
  const memory = await session.memory();
  if (memory?.ok) record.bytes = memory.total;
  if (digest) {
    const answer = await session.apply({op: 'digest'});
    if (answer?.ok) record.digest = answer.digest;
  }
  return record;
}
