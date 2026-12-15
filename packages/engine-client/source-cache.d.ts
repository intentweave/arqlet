import type {Graph} from '@arqlet/contracts';
import type {Session, SessionRecoveryOptions, createSession, Demand, DemandInit, DetailTarget, QueryInit} from './session.js';
import type {StoredSnapshot} from './snapshot-record.js';
import type {createViewController, ViewController} from './view-controller.js';

/** Provisional (#381): what `cache.view` gives: a controller on the source's entry, which stays pinned until `release()`. */
export interface CacheView {
  controller: ViewController;
  /** The facade the controller uses: locked per call, no refresh. */
  session: Session;
  /** Brings the source to the latest revision; the controller adopts the session's snapshot whenever the source revision the cache holds differs from the one the controller last took (also when another `use` moved it). Resolves with what `use` reports. */
  refresh(options?: UseOptions): Promise<{revision: number | string; how: RefreshKind; behind?: true; recovered?: true; /** Provisional (#403): how the controller took the new revision: from the session (`log`) or by the whole snapshot. Only when it took one. */ resync?: 'log' | 'snapshot'}>;
  /** Cancels the controller's queued steps and unpins the entry. Safe to call twice. */
  release(): Promise<void>;
}

/** Provisional (#276): a revision of a source as the host's database holds it. */
export interface SourceRevision {
  /** The host's own number (or text) for this state of the source: compared by equality, and with `minRevision` by order. */
  revision: number | string;
  /** The structure, complete: nodes, edges, memberships as an import takes them. */
  graph: Graph;
  /** Properties loaded with the revision, complete (`{nodes: {id: {key: value}}, edges}`); left out: none (see `loadProperties`). */
  payload?: {nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>};
  /**
   * Provisional (#354): an opaque key for the complete content of this revision (structure and properties, as sent): a
   * content hash, a per-row digest rolled up, or any text that differs whenever the content does. Where it equals the key of the
   * revision the cache holds, the content is taken as unchanged: nothing is compared or sent to the engine (the revision number
   * is updated). Equal keys for different content make the cache serve stale data, so a revision number is no substitute.
   */
  key?: string;
}

/**
 * Provisional (#276): what a host implements for its database. The cache never reads a database itself; a file, a
 * PostgreSQL table or Apache AGE are adapters of this one contract. All methods are asynchronous and must not mutate what
 * they return after resolving.
 */
export interface GraphSource {
  /** The revision the database has now, cheaply (a counter, a hash, a max(updated_at)). */
  latestRevision(sourceId: string): Promise<number | string>;
  /**
   * Provisional (#354): the key (see `SourceRevision.key`) of the latest revision, cheaply (without reading it). Where it equals
   * the key the cache holds for the resident source, the source is refreshed without `loadRevision`: its content did not change,
   * only its revision number. Answers `{key, revision}` from one read (preferred: the pair cannot straddle a commit) or a bare
   * key (the cache then reads `latestRevision` before and after and loads the revision when they differ). When only the revision
   * number moved, local edits to a cache-owned session are not reset. Optional.
   */
  latestKey?(sourceId: string): Promise<string | {key: string; revision: number | string}>;
  /** The latest revision with its structure (and optionally all properties). `revision` is the one actually read. */
  loadRevision(sourceId: string): Promise<SourceRevision>;
  /**
   * Provisional (#278, the demand protocol): the properties `keys` of `ids` as of `revision` (`keys: null`: every key of those ids, for a row demand); throws (or answers
   * nothing) when that revision is gone: the error reaches the caller of `properties`, whose next `use` refreshes the
   * source (the cache does not retry by itself). Ids without a value are simply left out.
   */
  loadProperties?(
    sourceId: string,
    revision: number | string,
    ids: {nodes: string[]; edges: string[]},
    keys: string[] | null,
  ): Promise<{nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>}>;
  /**
   * Provisional (#278, optional): one key of every element of `kinds` (labels for `on: 'nodes'`, types for `on: 'edges'`;
   * none: every element) as of `revision`, in one query. Without it the cache lists the ids with a structure query and
   * calls `loadProperties`. The answer is `{[id]: {[key]: value}}` for the elements that have a value.
   */
  loadColumn?(
    sourceId: string,
    revision: number | string,
    column: {on: 'nodes' | 'edges'; key: string; kinds?: string[]},
  ): Promise<Record<string, Record<string, unknown>>>;
  /** Provisional (#278, optional): the keys the source knows, per node kind and edge type, as of `revision` (the key catalog). */
  listKeys?(sourceId: string, revision: number | string): Promise<{nodes?: Record<string, string[]>; edges?: Record<string, string[]>}>;
  /**
   * Provisional (#305, optional): the stored snapshot of the source (a record `createSnapshotRecord` made, for example
   * decompressed from a file, an object store or a `bytea` column), or null/undefined when there is none. With it the cache
   * starts a source from the snapshot (`how: 'snapshot'`) instead of importing: no `loadRevision` when the snapshot is of
   * the latest revision, one when it must be brought there by `diff`. A record the cache cannot use (see
   * `SourceCacheStats.snapshots.rejected`) is ignored and the source is imported; throwing is the same as returning null.
   */
  loadSnapshot?(sourceId: string): Promise<StoredSnapshot | null | undefined>;
  /** Provisional (#305, optional): stores a record (after an import with `saveSnapshotAfterImport`, or by `cache.saveSnapshot`). A failure is counted, never raised to the caller of `use`. */
  saveSnapshot?(sourceId: string, record: StoredSnapshot): Promise<void>;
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
  /** As `session.import`. Where given it replaces the default as a whole (`{}` opts out). Default (provisional): a hierarchical source with more nodes than `importLimit` (default 10000) is imported with `{levelOfDetail: {nodes: importLimit}}`, keeping the whole structure with containers collapsed instead of dropping nodes. */
  importOptions?: Record<string, unknown>;
  /** Provisional (#294): `'onDemand'` (default) puts each session in the engine's on-demand layout mode (an idle source stays layout-pending, and a request for the view makes the layout); an engine without it is detected. `'immediate'`: a layout per patch. */
  layoutMode?: 'onDemand' | 'immediate';
  /** Provisional (#344, item 7): the property indexes each session is configured with, as `session.index(keys)`; a session reopened after eviction has them again. */
  index?: Array<string | {on?: 'nodes'; key: string}>;
  /**
   * Provisional (#250, ADR 0023 S2; default true): an evicted engine session is reopened from the session's checkpoint and
   * journal instead of imported again, when the source is still at the revision the session was imported from (the cache gives
   * the session that graph; the engine checks it against the checkpoint's digest); otherwise loaded again. `false` opts out;
   * an object sets the session's `checkpoint`, `maxJournal` and `maxJournalBytes`.
   */
  recovery?: boolean | Pick<SessionRecoveryOptions, 'checkpoint' | 'overhead' | 'maxJournal' | 'maxJournalBytes'>;
  /** Apply a source revision that is a lower number than the held one (a restored database). Default false: not applied, `how: 'behind'`. */
  allowRollback?: boolean;
  /** Provisional (#278): how many demands of one `query`, `details` or `find` the cache satisfies before it gives up (error code `demand`). Default 8. */
  maxRounds?: number;
  /** Provisional (#305): store a snapshot through `source.saveSnapshot` after every import that starts a source. Default false. It blocks the request that started the source until the record is stored, and the export's peak memory (about 2.9 GB at 1M nodes) is not admitted against `budgetBytes`: for small and medium sources; precompute large ones in a worker of their own. */
  saveSnapshotAfterImport?: boolean;
  /**
   * Provisional (#827): the form of the records the cache stores (`saveSnapshotAfterImport`, `cache.saveSnapshot`). `'json'` (default): the
   * JSON snapshot. `'binary'`: the binary file in `StoredSnapshot.binary`, which loads about 20 times faster and without a parse heap.
   * `'pending'`: the binary file made without laying out a pending view (the export of a view at the default limit costs seconds and
   * gigabytes otherwise); the session that loads it lays out on first use.
   */
  snapshotFormat?: 'json' | 'binary' | 'pending';
  /** Provisional (#305): check a stored snapshot's source graph against the digest in its record (it proves the record is intact, not that it matches the database: only `revision` does that; it costs a hash of the source graph at each cold start: 0.33 s at 1M nodes on the measured machine); records the cache saves always carry the digest. Default true. */
  verifyDigest?: boolean;
  /** Replaces `createSession` of this package (tests, a session with extras). */
  createSession?: typeof createSession;
}

/**
 * How a call found the source: loaded, started from a stored snapshot (`snapshot`, provisional, #305: and brought to the latest revision by `diff` where it was older), brought up to date by `diff` or by a new import, already current, or `behind`: the
 * source's latest revision is a lower number than the held one (a lagging replica) and was not applied (`allowRollback`
 * applies it); the held revision is served, flagged with `behind: true`. Null: not checked (`refresh: 'never'`).
 */
export type RefreshKind = 'load' | 'snapshot' | 'recovered' | 'diff' | 'import' | 'unchanged' | 'behind' | null;

export interface UseOptions {
  /**
   * Refuse (error code `stale`) when the source is below this revision. Numbers only (text revisions compare by equality:
   * a text revision or a text `minRevision` is the error `type`). Checked before the session is changed: a refused call
   * moves nothing. A source `behind` is refused when the held revision is below it.
   */
  minRevision?: number;
  /** `'never'` skips the check against `latestRevision` for a resident source. Default `'ifStale'`. */
  refresh?: 'ifStale' | 'never';
}

/**
 * Error codes of the cache: `stale`, `type` (minRevision with text revisions), `tooLarge` (alone over the budget), `budget`
 * (nothing idle to evict), `engine` (`refused: true` when the engine refused a `diff`: the session is unchanged), `unsupported`, `demand` (the engine still asked for properties after `maxRounds`),
 * `closed` (after `close`), `nested` (`use` of a source from inside its own callback; detected in Node).
 */
export interface SourceCacheError extends Error {
  code: 'stale' | 'type' | 'tooLarge' | 'budget' | 'engine' | 'unsupported' | 'closed' | 'nested' | 'demand';
  refused?: true;
}

export interface SourceCacheStats {
  budgetBytes: number;
  heldBytes: number;
  sources: Array<{sourceId: string; revision: number | string; bytes: number}>;
  loads: number;
  refreshes: {diff: number; import: number; unchanged: number; behind: number};
  evictions: number;
  failures: number;
  /** Imports whose `estimate` failed: a conservative size (2 KiB per node, 512 B per edge) was admitted instead. */
  estimateFailures: number;
  /** Engine sessions found gone and recovered (#250), and those that could not be (the source was loaded again). */
  recoveries: number;
  recoveryFailures: number;
  /**
   * Provisional (#305): `started` from a stored snapshot (also counted in `loads`), of which `diffed` to a newer revision;
   * `saved` and `saveFailures` of `saveSnapshot`; `rejected`: stored snapshots not used, by reason: `absent`, `error`
   * (`loadSnapshot` threw), `invalid`, `lean`, `options`, `ahead`, `bounded`, `engineVersion`, `digest`, `refresh`.
   */
  snapshots: {started: number; diffed: number; saved: number; saveFailures: number; rejected: Partial<Record<'absent' | 'error' | 'invalid' | 'lean' | 'options' | 'ahead' | 'bounded' | 'engineVersion' | 'digest' | 'refresh', number>>};
}

export interface SourceCache {
  /**
   * Runs `fn` on the source's session after the earlier calls for that source (one writer per source; different sources
   * run in parallel). Loads the source on first use and brings it to the host's latest revision first.
   */
  use<T>(sourceId: string, fn: (session: Session, info: {revision: number | string; how: RefreshKind; behind?: true; recovered?: true}) => T | Promise<T>, options?: UseOptions): Promise<T>;
  /**
   * Provisional (#381): a view controller driven from the source's cache entry. The entry is pinned (never evicted for the
   * budget) until `release()`. The controller's session is a facade: each call it makes on the entry's session runs under the
   * source's lock as a `use` does, with `refresh: 'never'` (a view never moves to a new revision by itself), and its
   * `resolveDemand` is `resolve` unless `controller.resolveDemand` is given (so the host never nests calls). `refresh()`
   * brings the source to the host's latest revision and hands the session's snapshot to the controller when it changed (a
   * step started on the old revision answers stale; the history starts over after an `import`, `load` or `recovered`). The
   * entry's session is the source's one session: the controller's steps change it, as an editing `use` callback does.
   * Properties are asked for the revision held: a source without history throws for an older one, which shows as
   * `properties: 'error'` in the details until `refresh()`. Rejects with code `released` after `release()`, `evicted` when an explicit `evict`, a failed refresh or `dropAfter` ended the pinned entry (the controller's calls then reject until `refresh()` binds the handle to the reloaded entry and the controller starts over), `closed`, or what
   * `use` rejects with.
   */
  view(sourceId: string, options?: UseOptions & {controller?: Parameters<typeof createViewController>[1]; /** Provisional (#403): `log` (default) lets the controller draw again from the session when the change log covers the gap, `snapshot` always hands over the whole snapshot. */ resync?: 'log' | 'snapshot'}): Promise<CacheView>;
  /** Provisional (#278): loads `keys` of `ids` from the source into the session's content and marks them loaded, only what is missing; resolves with the count of ids loaded. For loading ahead of a read: `query`, `details` and `find` load what they need by themselves. */
  properties(sourceId: string, ids: {nodes?: string[]; edges?: string[]}, keys: string[], options?: UseOptions): Promise<number>;
  /**
   * Provisional (#278): `session.query` on the source's session; when the engine answers a demand (a property the query
   * reads is not loaded) the cache loads it through `loadProperties` (or `loadColumn`) and asks again, up to `maxRounds`.
   * Resolves with the engine's final answer (also an error, or a demand refused for its size); rejects with code `demand` when the rounds run out.
   */
  query(sourceId: string, text: string, init?: QueryInit & UseOptions): Promise<Awaited<ReturnType<Session['query']>>>;
  /** Provisional (#278): `session.details` with the demand satisfied as for `query`. */
  details(sourceId: string, target: DetailTarget, init?: {limit?: number} & DemandInit & UseOptions): Promise<Awaited<ReturnType<Session['details']>>>;
  /** Provisional (#336): satisfies a demand the engine answered through `source.loadProperties`, for `createViewController(session, {resolveDemand})`; rows-only demands are a prefetch. Rejects with code `demand` when it names more than `maxIds` (default 10000) ids. */
  resolve(sourceId: string, demand: Demand, options?: UseOptions & {maxIds?: number}): Promise<void>;
  /** Provisional (#278): `session.find` with the demand satisfied as for `query` (`key` searches one property). */
  find(sourceId: string, text: string, init?: {limit?: number; nodeKinds?: string[]; key?: string} & DemandInit & UseOptions): Promise<Awaited<ReturnType<Session['find']>>>;
  /** Provisional (#278): the key catalog of the source at the revision held (`source.listKeys`); null when it has none. */
  keys(sourceId: string, options?: UseOptions): Promise<{nodes?: Record<string, string[]>; edges?: Record<string, string[]>} | null>;
  /** Provisional (#305): stores the source's snapshot at the revision it holds through `source.saveSnapshot` (the source is brought to the latest revision first). Resolves whether it was stored. */
  saveSnapshot(sourceId: string, options?: UseOptions & {/** Provisional (#827): the form of this record (see `snapshotFormat`). */ format?: 'json' | 'binary' | 'pending'}): Promise<boolean>;
  /** Ends the source's session; the next use loads it again. Resolves whether one was resident. Inside a callback for the same source (or while one runs) it resolves at once and drops the session when the callback ends. */
  evict(sourceId: string): Promise<boolean>;
  stats(): SourceCacheStats;
  /** Refuses new calls, waits for calls and loads under way, then ends every session and the engines opened per source. Not to be awaited from inside a callback (it waits for that callback). */
  close(): Promise<void>;
}

/** Provisional (#276, ADR 0023 addendum): a cache of resident sessions, one per source, under a byte budget. */
export function createSourceCache(options: SourceCacheOptions): SourceCache;
