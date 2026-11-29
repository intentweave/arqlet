// The record a host stores for a warm start of the source cache (provisional, #305): a whole snapshot of a session with the
// revision of the source it was made from and what a cold start checks against. Pure: no I/O; the host compresses and
// stores it (see docs/integration-guide.md, "Warm start from a stored snapshot").

/**
 * Makes the record of a resident session (`createSession(engine, {resident: true})`, imported from the source's
 * `revision`): `{revision, snapshot, payload?, options?, limit?, bytes, digest?}`. `options` and `limit` are the ones the
 * session was imported with (the cache starts from the record only when its own `importOptions` and `importLimit` are the
 * same). `payload` is the complete payload of a source whose revisions carry their properties (left out with
 * `loadProperties`). `digest: false` leaves the digest of the source graph out (then a cold start cannot verify it).
 * A layout the session deferred is made first (`exportSnapshot` does).
 */
export async function createSnapshotRecord(session, {revision, payload, options, limit, digest = true} = {}) {
  if (revision === undefined) throw TypeError('createSnapshotRecord needs the revision of the source');
  const snapshot = await session.exportSnapshot();
  if (!snapshot) throw Error('The session has no snapshot');
  const record = {revision, snapshot};
  if (payload !== undefined) record.payload = payload;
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
