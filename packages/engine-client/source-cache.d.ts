import type {Graph} from '@arqlet/contracts';
import type {Session, createSession} from './session.js';

/** Provisional (#276): a revision of a source as the host's database holds it. */
export interface SourceRevision {
  /** The host's own number (or text) for this state of the source: compared by equality, and with `minRevision` by order. */
  revision: number | string;
  /** The structure, complete: nodes, edges, memberships as an import takes them. */
  graph: Graph;
  /** Properties loaded with the revision, complete (`{nodes: {id: {key: value}}, edges}`); left out: none (see `loadProperties`). */
  payload?: {nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>};
}

/**
 * Provisional (#276): what a host implements for its database. The cache never reads a database itself; a file, a
 * PostgreSQL table or Apache AGE are adapters of this one contract. All methods are asynchronous and must not mutate what
 * they return after resolving.
 */
export interface GraphSource {
  /** The revision the database has now, cheaply (a counter, a hash, a max(updated_at)). */
  latestRevision(sourceId: string): Promise<number | string>;
  /** The latest revision with its structure (and optionally all properties). `revision` is the one actually read. */
  loadRevision(sourceId: string): Promise<SourceRevision>;
  /**
   * Stand-in for the demand protocol (#278): the properties `keys` of `ids` as of `revision`; throws (or answers
   * nothing) when that revision is gone. Ids without a value are simply left out.
   */
  loadProperties?(
    sourceId: string,
    revision: number | string,
    ids: {nodes: string[]; edges: string[]},
    keys: string[],
  ): Promise<{nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>}>;
}

type EngineLike = Parameters<typeof createSession>[0];

export interface SourceCacheOptions {
  source: GraphSource;
  /** One engine for every session (`@arqlet/node`, or a WASM engine). Give this or `openEngine`. */
  engine?: EngineLike;
  /** One engine per source (for example a new worker); ended with `closeEngine` when its source is evicted. */
  openEngine?(sourceId: string): EngineLike | Promise<EngineLike>;
  closeEngine?(engine: EngineLike): unknown;
  /** The bound on the estimated heap of all resident sources together (default: none). */
  budgetBytes?: number;
  /** As `session.import`. */
  importLimit?: number;
  importOptions?: Record<string, unknown>;
  /** Replaces `createSession` of this package (tests, a session with extras). */
  createSession?: typeof createSession;
}

/** How a call found the source: loaded, brought up to date by `diff` or by a new import, or already current (null: not checked). */
export type RefreshKind = 'load' | 'diff' | 'import' | 'unchanged' | null;

export interface UseOptions {
  /** Refuse (error code `stale`) when the source, after a refresh, is below this revision (numbers only). */
  minRevision?: number;
  /** `'never'` skips the check against `latestRevision` for a resident source. Default `'ifStale'`. */
  refresh?: 'ifStale' | 'never';
}

/** Error codes of the cache: `stale`, `tooLarge` (alone over the budget), `budget` (nothing idle to evict), `engine`, `unsupported`. */
export interface SourceCacheError extends Error {
  code: 'stale' | 'tooLarge' | 'budget' | 'engine' | 'unsupported';
}

export interface SourceCacheStats {
  budgetBytes: number;
  heldBytes: number;
  sources: Array<{sourceId: string; revision: number | string; bytes: number}>;
  loads: number;
  refreshes: {diff: number; import: number; unchanged: number};
  evictions: number;
  failures: number;
}

export interface SourceCache {
  /**
   * Runs `fn` on the source's session after the earlier calls for that source (one writer per source; different sources
   * run in parallel). Loads the source on first use and brings it to the host's latest revision first.
   */
  use<T>(sourceId: string, fn: (session: Session, info: {revision: number | string; how: RefreshKind}) => T | Promise<T>, options?: UseOptions): Promise<T>;
  /** Provisional stand-in for #278: loads `keys` of `ids` from the source into the session's content, only what is missing; resolves with the count of ids loaded. */
  properties(sourceId: string, ids: {nodes?: string[]; edges?: string[]}, keys: string[], options?: UseOptions): Promise<number>;
  /** Ends the source's session; the next use loads it again. Resolves whether one was resident. */
  evict(sourceId: string): Promise<boolean>;
  stats(): SourceCacheStats;
  /** Ends every session. */
  close(): Promise<void>;
}

/** Provisional (#276, ADR 0023 addendum): a cache of resident sessions, one per source, under a byte budget. */
export function createSourceCache(options: SourceCacheOptions): SourceCache;
