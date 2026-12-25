import type {Graph, GraphPatch, LayoutOptions, Scene, Snapshot} from '@arqlet/contracts';
import type {PayloadChange} from './session.js';
import type {Run} from './wasm-client.js';

/** Provisional (#252): a view the writer precomputes. */
export interface WriteView {
  name: string;
  /** The most nodes the view selects (default 10000, the engine's largest). */
  limit?: number;
  options?: LayoutOptions;
  /** Requests applied after the import, for example `{op: 'toggle', nodeId}`. */
  setup?: Array<{op: string; [key: string]: unknown}>;
}

/** Provisional (#252): a revision of the host's source (its own number or text). */
export type WriteRevision = number | string;

/**
 * Provisional (#1221): the properties a change group sets, unsets or clears. Keys named `id`, `kind`, `label`, `parentId`
 * or `weight` are refused; ids the graph does not have are kept.
 */
export type WritePayload = Pick<PayloadChange, 'set' | 'unset' | 'clear'>;

/** Provisional (#1221): all properties of a version. Keep it to `resume`. */
export interface WriteContent {
  contentRevision: number;
  nodes: Record<string, Record<string, unknown>>;
  edges: Record<string, Record<string, unknown>>;
}

/** Provisional (#252): one view of a stored version. */
export interface WriteRecord {
  view: string;
  /** Lean (`sourceDigest`, no `sourceGraph`); whole for a bounded view. */
  snapshot: Snapshot;
  scene: Scene;
}

/** Provisional (#252): what the store gets, once per version, with every view. */
export interface WriteVersion {
  revision: WriteRevision;
  /** `null` for the version of `open`. */
  baseRevision: WriteRevision | null;
  /** The digest of the source graph. */
  digest: string;
  views: WriteRecord[];
  /** The properties this version changed (of `open` or of the group), as given; absent when it changed none. */
  payload?: WritePayload;
  /** Present once the writer has properties. */
  contentRevision?: number;
}

/**
 * Provisional (#252): stores a version, all of it or nothing (one transaction); a throw means not stored. `source()` answers
 * the source graph of this version in the engine's order (an export of the whole graph); keep it to `resume`. `content()`
 * answers all properties of this version (their cost grows with the content, not with the change: `version.payload` is the
 * change). Do not call the writer from inside the store.
 */
export type WriteStore = (version: WriteVersion, context: {source(): Promise<Graph>; content(): Promise<WriteContent>}) => void | Promise<void>;

export interface WriteRefusal {
  ok: false;
  error: string;
  /** The group (or the import, or its properties) was refused for `view`; nothing was stored or changed. */
  refused?: true;
  view?: string;
  /** The group's `baseRevision` is not the writer's revision. */
  stale?: true;
  /** The store failed, or an earlier failure is still open: `flush()` or `resume()`. */
  unstored?: true;
  /** An engine call failed: `resume()` from a stored version. */
  broken?: true;
}

export type WriteAnswer = {ok: true; version: WriteVersion} | WriteRefusal;

/** Provisional (#252): a layout session per view in the write path (ADR 0023, step W1). */
export interface WriteSession {
  readonly revision: WriteRevision | undefined;
  open(graph: Graph, init: {revision: WriteRevision; payload?: WritePayload}): Promise<WriteAnswer>;
  /** A group holds a `patch`, a `payload` or both. */
  apply(group: {revision: WriteRevision; baseRevision: WriteRevision; patch?: GraphPatch; payload?: WritePayload}): Promise<WriteAnswer>;
  flush(): Promise<WriteAnswer>;
  resume(version: WriteVersion, init?: {source?: Graph; content?: WriteContent}): Promise<WriteAnswer>;
  close(): Promise<{ok: boolean}>;
}

/** Provisional (#252): `engine` is any engine with sessions (`loadEngine`, `workerRun`, `httpRun`, `@arqlet/node`). */
export function createWriteSession(engine: Run | {openSession?: unknown}, init: {views: WriteView[]; store: WriteStore}): WriteSession;
