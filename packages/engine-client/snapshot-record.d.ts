import type {Snapshot} from '@arqlet/contracts';
import type {Session} from './session.js';

/** Provisional (#305): what a host stores per source so that a cold cache can start from it (`GraphSource.loadSnapshot`). */
export interface StoredSnapshot {
  /** The revision of the source the snapshot was made from (the host's own number or text). */
  revision: number | string;
  /** A whole snapshot, with its source graph (a lean one cannot be continued by `diff` and is not used). */
  snapshot: Snapshot;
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
  init: {revision: number | string; options?: Record<string, unknown>; limit?: number; digest?: boolean},
): Promise<StoredSnapshot>;
