import type {Snapshot} from '@arqlet/contracts';
import type {Session} from './session.js';

/** Provisional (#305): what a host stores per source so that a cold cache can start from it (`GraphSource.loadSnapshot`). */
export interface StoredSnapshot {
  /** The revision of the source the snapshot was made from (the host's own number or text). */
  revision: number | string;
  /** A whole snapshot, with its source graph (a lean one cannot be continued by `diff` and is not used). Not with `binary`. */
  snapshot?: Snapshot;
  /**
   * Provisional (#827): the snapshot as a binary file (ADR 0046, `createSnapshotRecord(session, {binary: true})`) in place of `snapshot`:
   * it holds the content and the change log's number too (`content` and `sequence` are not used with it). The cache loads it without a
   * JSON parse and continues it with `diff` as it does the JSON record; a file of another engine version, or one the engine refuses, is
   * rejected as `engineVersion` or `invalid`. With `pending: true` the file was made with the first layout pending, so it carries no
   * drawing: the loaded session lays out on first use.
   */
  binary?: Uint8Array | AsyncIterable<Uint8Array> | Iterable<Uint8Array>;
  /**
   * Provisional (#1133): with `chunkBytes`, `createSnapshotRecord` gives `binary` as an async iterable of chunks (read once) and here the
   * file's length. `loadSnapshot` may give such an iterable too: the engine reads it as it comes, never as a whole; a stream that is
   * cut or wrong is rejected as `invalid` and the session is not loaded.
   */
  size?: number;
  /** Provisional (#1133): ends a streamed `binary` that is not read to its end (frees the engine's export). */
  close?(): void;
  /** The session's content as `content()` gave it (loaded properties, their revision and marks); left out where empty. */
  content?: {contentRevision: number; nodes: Record<string, Record<string, unknown>>; edges: Record<string, Record<string, unknown>>; loaded?: unknown};
  /** The change log's number of the session (`content()`), so the restored session continues it. */
  sequence?: number;
  /** The `importOptions` and `importLimit` it was made with: a cache with others imports instead. */
  options?: Record<string, unknown>;
  limit?: number;
  /** The measured heap of the session it was made from: the cold start's admission size. */
  bytes?: number;
  /** The digest of the source graph, checked after the load (`verifyDigest`). It proves the record is intact, not that it matches the database: only `revision` ties it to the source. */
  digest?: string;
}

/** Provisional (#305): the record of a resident session imported from `revision`. */
export function createSnapshotRecord(
  session: Session,
  init: {revision: number | string; options?: Record<string, unknown>; limit?: number; digest?: boolean; binary?: boolean; pending?: boolean; chunkBytes?: number},
): Promise<StoredSnapshot>;
