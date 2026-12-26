import type {DetailsAnswer, FindAnswer, Graph, GraphNeighbourhood, GraphPatch, GraphTrace, Hidden, NeighbourhoodAnswer, Overview, OverviewRequest, Scene, Snapshot, TraceAnswer} from '@arqlet/contracts';
import type {SceneColumns} from './columns.js';
import type {EngineRequest, EngineResponse, LensDefinition, OverviewPlaces, Run} from './wasm-client.js';

/** The snapshot a session holds or answers: the contract's, and while a deferred layout is pending (#294, #598) its marks. */
export type SessionSnapshot = Snapshot & {layoutPending?: boolean; layoutRevision?: number; pendingPatches?: number};

/** An engine answer as the session reports it. `stale`: an import or reset overtook the change, nothing was applied. */
/** Provisional (drag API): a move gesture of `Session.drag`. */
export interface DragHandle {
  /** The node being moved. */
  readonly node: string;
  /** Whether the gesture still takes positions (not dropped, cancelled or refused). */
  readonly active: boolean;
  /** Steps sent, positions replaced by a newer one before they were sent, and steps the engine applied. */
  readonly stats: {sent: number; coalesced: number; applied: number};
  /** The answer to picking the node up (the first step). */
  readonly begun: Promise<SessionResult>;
  /**
   * A newer position (and optionally newer positions of the others). Positions that arrive while one is computed replace
   * each other: only the newest is sent. Resolves with the answer of the step that carried it, or `{ok: true, unchanged}`
   * when a newer position took its place.
   */
  move(position: {x: number; y: number}, others?: Record<string, {x: number; y: number}>): Promise<SessionResult>;
  /**
   * Applies the last position and ends the gesture; the node stays pinned there, or with `release` the layout may move it
   * again. With `settle`, force-directed areas settle afterwards (`op: settle`).
   */
  drop(init?: {release?: boolean; settle?: boolean}): Promise<SessionResult>;
  /** Ends the gesture and puts the node (and the others) back where they were. */
  cancel(): Promise<SessionResult>;
}

/** Provisional (#727): `carry` of a `toggle`: `true` continues the drawing, `'required'` refuses where it cannot, `{tolerance}` sets what counts as kept. */
export interface ToggleOptions {
  carry?: true | 'required' | {tolerance: number};
}

/** Provisional (#727): the answer of a `toggle` with `carry`; `kept` lists ids here (an import's `kept` of `SessionResult` counts). */
export interface ToggleResult extends Omit<SessionResult, 'kept' | 'dropped'> {
  kept?: string[];
  moved?: {id: string; dx: number; dy: number}[];
  added?: string[];
  removed?: string[];
  /** Why the toggle was laid out whole instead of continuing the drawing. */
  declined?: string;
}

/** Provisional (#1153): the edge a `liftRow` draws. A collection has its multiplicity in `endLabels.target`. */
export interface LiftedEdge {
  id: string;
  kind: string;
  /** The label along the edge (`options.edgeLabels`). */
  label?: {text: string; width: number; height: number};
  /** The labels at its ends (`options.edgeEndLabels`). */
  endLabels?: {source?: {text: string; width: number; height: number}; target?: {text: string; width: number; height: number}};
}

/**
 * Provisional (ADR 0054, S1): what a `fold` did. Without `compact` the tombstones stay (positions are stable) and no chunk is
 * rebuilt: `nodeChunksKept` equals `nodeChunks` (the same `Arc`s), `nodeChunksTouched` counts the chunks the writes since the last
 * fold had changed (they are the base from now on). With `compact: true` the tombstones are removed (`tombstonesRemoved`), the
 * entries behind the first one move down and `nodeChunksKept` counts the chunks in front of it that kept their `Arc`.
 */
export interface FoldStats {
  /** The elements the writes touched since the last fold. */
  delta: number;
  compacted: boolean;
  /** Tombstones left (the folded source) and removed (a compaction). */
  tombstones: number;
  tombstonesRemoved: number;
  nodeChunks: number;
  nodeChunksTouched: number;
  nodeChunksKept: number;
  edgeChunks: number;
  edgeChunksTouched: number;
  edgeChunksKept: number;
  nodes: number;
  edges: number;
}

/**
 * Provisional (ADR 0055 L1, #726): the `render` key of an operation `lens` request. It replaces the `render` of the lens (its default) for this
 * answer and for the view the request opens or switches; the lens definition is not changed and `lensVersion` advances. A strategy that does
 * not allow a form (`organic` with `as: 'lanes'`) is refused naming both. It **replaces** the lens's `render` wholesale: `as`, bus options
 * (`busStyle`, `trunks`) and the rest of the stored `render` are not kept, and `strategy` is required (as in a lens's own `render`).
 */
export interface LensRenderKey {
  strategy: 'layered' | 'pack' | 'overview' | 'organic';
  /** `'scene'` (#726, ADR 0055 section 8): `organic` and `pack` only; the groups are containers with routes, as the layered rendering draws them. */
  as?: 'containers' | 'lanes' | 'bus' | 'scene';
  [option: string]: unknown;
}

/**
 * Provisional (ADR 0055 L3, #726): the union of the members of the open lens views of a session, each member once. `lens` requests take
 * `view: name` (several layered lens views side by side; without it the one unnamed view as before) and a lens takes `subgraph: {seeds, expand?}`
 * (the members of the view, as in an overview lens; without it the session's whole resident graph); `{op: 'lens', close: name}` (`true`: the
 * unnamed view) closes a view and answers `{closed, released, kept, union}`. The `memory` answer has it as `lensUnion` while a view is open, and
 * `parts.lensViews` has the drawings. `bytes` is the portable model of the members (a node, and an edge joining two members of one view) held
 * once, `bytesApart` what the views would hold apart. A view that would take the session over `maxBytes` is refused as `tooLarge`.
 */
export interface LensUnion {
  views: number;
  /** Members, each once. */
  members: number;
  /** Members counted once per view that holds them. */
  memberRefs: number;
  /** Members held by two views or more. */
  shared: number;
  /** Number of views holding a member to the number of members held by that many. */
  counts: {[views: string]: number};
  bytes: number;
  bytesApart: number;
  /** `view` is null for the unnamed view. */
  /**
   * `view` is null for the unnamed view. `sourceRevision` is the source revision the view was drawn at; `behind` is true once the source moved
   * on (a write): the view still holds the members it recorded when drawn (re-deriving views after a write is ADR 0055 L4).
   */
  perView: {view: string | null; members: number; bytes: number; lensVersion: number; sourceRevision: number; behind?: true}[];
}

/** Provisional (ADR 0055 L3): the answer of `{op: 'lens', close}`. `released`: members no other view needs; `kept`: members the union still holds (equal to `union.members`). */
export interface LensCloseAnswer {
  ok: true;
  /** The name of the closed view; null for the unnamed one. */
  closed: string | null;
  released: number;
  kept: number;
  union: LensUnion;
}

/** Provisional (ADR 0055 L3): a lens answer of a named view carries `view`, its name; the unnamed view's answer has none. */
export interface LensViewEcho {
  view?: string;
}

/**
 * Provisional (ADR 0055 L5, #1028): the operation `lens` on a scope session. A lens that reads beyond the session's scope answers this
 * demand; load the blocks as for `openScope` and repeat the request with all blocks so far (`blocks`) and `round: demand.round`.
 * The blocks are read for that request only and the session's scope does not grow, unless the request says `retain: true` (#1218, see
 * {@link LensRetained}). A block with `children: true` also certifies the containment children of its ids.
 */
export interface LensDemandAnswer {
  ok: false;
  error: 'demand';
  demand: {blocks: {on: 'adjacency'; ids: string[]; direction: 'both'; children?: true}[]; round: number};
  demandSize: number;
  completeness: {complete: false; reason: 'demand'; storeRevision: unknown};
}

/**
 * Provisional (#1218): `retained` of a `lens` answer whose request said `retain: true` (scope sessions only) and whose blocks brought
 * something to keep. The blocks' ids are members now, as after an `expandScope` of them: the session's `revision` advanced, its drawing
 * was patched (`layoutVersion`), its change log was cleared (a replica resyncs) and other lens views are behind until asked again.
 * The same lens then demands nothing; `lensUnion.bytes` counts the members and `evictScope` releases them. A refused lens, a demand,
 * a scope budget (`budget`; nothing is evicted for a lens) and `maxBytes` (`tooLarge`) keep nothing.
 */
export interface LensRetained {
  nodes: number;
  edges: number;
  revision: number;
  layoutVersion: number;
}

/**
 * Provisional (ADR 0055 L5): what a lens answer of a scope session covers (`completeness`). With a `subgraph` it is complete. Without
 * one the lens reads the session's members (and the group nodes of its relation steps): `reason: 'scope'` while the scope is cut.
 */
export interface LensCompleteness {
  complete: boolean;
  storeRevision: unknown;
  reason?: 'scope';
  openEnds?: number;
  boundaryNodes?: string[];
}

/**
 * Provisional (ADR 0055 L2, #726): the groups of a lens switch with `start.carry`, beside `kept`, `moved`, `added` and `removed`.
 * `kind` is the form of the new drawing: `containers` (group boxes), `lanes` (the lanes of the memberships dimension) or `bus` (bus lines).
 * No request or result type of the operation `lens` exists in the packages yet, so these two are not attached to one.
 */
export interface LensContainersReport {
  kind: 'containers' | 'lanes' | 'bus';
  /** Containers (groups) the new drawing has and the earlier one has not; `carriedMembers` of their members had a place before. */
  added: {id: string; placed: 'new'; /** Not given for `bus`. */ carriedMembers?: number}[];
  /** Containers the earlier drawing had and the new one has not (its members keep their places where the layout allows). */
  removed: string[];
}

export interface SessionResult {
  ok: boolean;
  /** Provisional (ADR 0054, S1): on the answer of a write to a chunked source that asked for `recommendations`: the writes since its last fold passed their share of its elements; the host decides when to `fold`. */
  foldRecommended?: true;
  /** Provisional (ADR 0054, S1): on the answer of a write to a chunked source that asked for `recommendations`: the tombstones passed their share of its positions; the host decides when to `fold({compact: true})`. */
  compactRecommended?: true;
  snapshot?: SessionSnapshot;
  error?: string;
  stale?: boolean;
  /** `expand`/`collapse`: the container was in that state already; no engine call was made. */
  unchanged?: boolean;
  /**
   * Provisional (#349): on the answer of an `import` whose view is a selection of the graph (more nodes than `limit` selects):
   * what the view keeps and what it leaves out of the whole graph the session holds. Absent when the view kept every node.
   */
  kept?: ImportCounts;
  dropped?: ImportCounts;
  /** Provisional (#294, #350): the layout is pending (a deferred import or patch); there is no scene in the answer. */
  layoutPending?: boolean;
}

/** Provisional (#349): roots (nodes without a parent), nodes and edges (with a target) of the graph. */
export interface ImportCounts {
  roots: number;
  nodes: number;
  edges: number;
}

/** The object form of one side of `set`: ids to properties. */
export type PayloadRows = Record<string, Record<string, unknown>>;

/**
 * Provisional (#342): the columnar form of one side of `set`, for large loads: one column per key with one value per id (in
 * the order of `ids`), `null` meaning no value for that id (the key is left alone there; to store a null use the object form).
 * An id with no value in any column gets no properties. Checked, applied, logged and answered as the object form (same
 * content, `contentRevision` and errors); a column must have as many values as `ids`, and an object with a list `ids` is this
 * form (a node named `ids` in the object form holds an object, so there is no confusion). Not for `unset`.
 */
export interface ColumnarSet {
  ids: string[];
  columns?: Record<string, unknown[]>;
}

/** Provisional (#342): rows (`{id: {key: value}}`) as a `ColumnarSet`; null and undefined values are left out. Throws a `TypeError` for a row that is not an object and for a number that is not finite (JSON would write it as null). */
export function columnarSet(rows: PayloadRows): ColumnarSet;

/**
 * Provisional (ADR 0023, R1): one change of a session's content. Values are JSON; an integer stays an integer.
 *
 * Reserved keys: a property may not be named `id`, `kind`, `label`, `parentId` or `weight` (on a node or an edge): a query
 * and `details` read those from the model itself, so a content key of that name is refused (naming the key and the list)
 * rather than silently overridden. Use another name (`owner`, `title`, `parent`, ...).
 */
export interface PayloadChange {
  /** Per side, the properties as rows (`{id: {key: value}}`) or, provisional (#342), as columns (`ColumnarSet`). */
  set?: {nodes?: PayloadRows | ColumnarSet; edges?: PayloadRows | ColumnarSet};
  unset?: {nodes?: Record<string, string[]>; edges?: Record<string, string[]>};
  clear?: boolean;
  expectedContentRevision?: number;
  /**
   * Provisional (#278, demand protocol): what the host loaded with this change. The first `loaded` of a session puts it in
   * on-demand mode: a property that is neither present nor marked as loaded is *not loaded*, and a query, `details` or `find`
   * that needs it answers a demand instead of reading null. `{}` starts the mode with nothing loaded; `{complete: true}`
   * ends it (the content is complete, a missing key is null). A new import ends it too.
   */
  loaded?: LoadedMarks;
}

/** Provisional (#278): which properties a host loaded. */
export interface LoadedMarks {
  /** `key` is loaded for the elements of `kinds` (labels for nodes, types for edges), or for the listed `ids`, or for every element when neither is given; absent values are known absent. */
  columns?: Array<{on: 'nodes' | 'edges'; key: string; kinds?: string[]; ids?: string[]}>;
  /** Every property of these elements is loaded. */
  rows?: {nodes?: string[]; edges?: string[]};
  /** True: the content is complete from here on (ends the on-demand mode). */
  complete?: boolean;
}

/**
 * Provisional (#278): what a query, `details` or `find` needs loaded. `columns`: one key of the elements of `kinds`, of the
 * listed `ids`, or of every element when it has neither. `rows`: every property of the listed elements. `round` counts the
 * demands of one request (pass it back with the next ask).
 */
export interface Demand {
  columns: Array<{on: 'nodes' | 'edges'; key: string; kinds?: string[]; ids?: string[]}>;
  rows: {nodes: string[]; edges: string[]};
  round: number;
}

/** Provisional (#278): the answer of a read on an on-demand session when properties are missing. Nothing was read as null. */
export interface DemandAnswer {
  ok: false;
  error: string;
  demand: Demand;
  /** The cells the demand asks for (elements times keys; for rows, elements). */
  demandSize: number;
}

/** Provisional (#278): a demand larger than `maxDemand` is refused with its size. */
export interface DemandRefused {
  ok: false;
  error: string;
  demandSize: number;
  maxDemand: number;
}

/** Provisional (#278): the limits and the round of a request on an on-demand session. */
export interface DemandInit {
  /** The most cells (elements times keys) a demand may ask for; default 100 000. */
  maxDemand?: number;
  /** A column demand lists the ids missing up to this many, else names the kinds; default 256. */
  maxDemandIds?: number;
  /** The `round` of the last demand, when this repeats a request after loading. */
  round?: number;
}

/**
 * Provisional (#605, ADR 0048 stage 2): the form a session holds its whole graph in. `flat` (the default, never named in an answer)
 * is the engine's own lists; `compact` holds a bounded, deferred import (`layout: 'defer'`, `limit` below the graph's size) as interned
 * columns and serves `memory` only: any other operation answers `{ok: false, error: 'graphForm', op, graphForm: 'compact', message}`.
 */
export type GraphForm = 'flat' | 'compact';

/** Provisional (ADR 0023, R7): what a session holds, in estimated heap bytes per part. */
export interface SessionMemory {
  ok: true;
  estimated: true;
  /** `parts.lensViews` (ADR 0055 L3): the drawings of the open lens views, present while one is open. */
  parts: Record<string, number> & {lensViews?: number};
  total: number;
  nodes: number;
  perNode: number;
  /** Provisional (ADR 0055 L3): the union of the members of the open lens views; present while a view is open, not part of `total`. */
  lensUnion?: LensUnion;
  /** Provisional (#605): `'compact'` while the session holds its whole graph as the compact base; absent for the flat form. */
  graphForm?: 'compact';
  /** Provisional (ADR 0054, S1): while the source is chunked: the elements touched since its last fold, its live elements, and whether a fold is recommended. */
  fold?: {delta: number; base: number; recommended: boolean; recommendAtPerMille: number; tombstones: number; positions: number; compactRecommended: boolean; compactAtPerMille: number};
  /** Provisional (#605): the form was asked for and the session holds the flat form, with the reason (`unbounded`, `layoutNow`, `tooManyKinds`, `tooLarge`, `shapeGeometry`). */
  graphFormRequested?: 'compact';
  graphFormReason?: 'unbounded' | 'layoutNow' | 'tooManyKinds' | 'tooLarge' | 'shapeGeometry';
  /**
   * Provisional (#766): `total` by what the bytes hold, beside `parts` (not in it). The eleven figures add up to `total` to the
   * byte. `ids`: the id strings of nodes and edges; `idCopies`: `parentId`, `source` and `target`, which name another element by a
   * copy of its id; `kindsAndLabels`; `records`: the node and edge structs; `adjacency`: the parent, container and edge-end vectors
   * of the structure's index; `indexes`: id lookups; `layoutState`: boxes, routes, plans, columns, overview, kept revisions and a
   * pending layout; `changeLog`; `caches`: the query index and the patch cache; `content`: properties; `other`: ports, buses and
   * memberships, the scope record and an open batch. Heap bytes as estimated, not RSS: it does not count the allocator's slack, the
   * import's transient copies or pages the process keeps (`benchmarks/results/memory-breakdown-20261214.md`).
   */
  breakdown?: {
    ids: number;
    idCopies: number;
    kindsAndLabels: number;
    records: number;
    adjacency: number;
    indexes: number;
    layoutState: number;
    changeLog: number;
    caches: number;
    content: number;
    other: number;
  };
  /**
   * Provisional (ADR 0049 section 3): the payload (properties of nodes and edges) of a session that loads it on demand, apart, in the
   * portable model (not the heap; `parts.content` is that and is already in `total`). `budget` and `evicted` (elements evicted since
   * the budget was set) only with a payload budget.
   */
  payload?: {bytes: number; budget?: number; evicted?: {nodes: number; edges: number}};
  /** Provisional (#513): what the overview's result cache holds and has served; present once an overview used it. */
  overviewCache?: { entries: number; hits: number; misses: number };
  /** From the WASM engine: the module's live heap, counted. */
  heapBytes?: number;
  /** Provisional (ADR 0024, C3), from the WASM engine: the highest live heap since the previous `memory` or `release`. */
  heapPeakBytes?: number;
  /** From the WASM engine: the size of its linear memory, which is never given back. */
  linearMemoryBytes?: number;
}

/**
 * Provisional (ADR 0024, C3): the heap a request will need at its peak, estimated before it runs. A calibrated estimate,
 * not a guarantee: measured at or above the peak on the calibration graphs with a margin of 1.15, it can fall below on
 * graph shapes it was not calibrated on, and natively the resident memory can be up to 3 times the counted heap it
 * estimates (macOS). It does not validate the request (a stale revision is estimated all the same). See
 * `benchmarks/results/memory-estimate-20261201.md`.
 */
export interface MemoryEstimate {
  ok: true;
  estimate: {
    /** The estimated operation. */
    op: string;
    /** The kind of its cost: `import`, `overview`, `open`, `keep`, `patch` or `refine`. */
    kind: 'import' | 'overview' | 'open' | 'keep' | 'patch' | 'refine';
    /** The engine's target: type sizes differ, so each build estimates for itself. */
    target: 'native64' | 'wasm32';
    /** The estimated peak in bytes (heap bytes; in WASM, linear memory of a fresh worker). */
    bytes: number;
    /**
     * The parts it adds up: the request text, reading it and the answer, the source graph's structure, the layout, and
     * the content a `change` brings, and what the structural floor (reading the request and handling the whole source)
     * adds when it is above the rest.
     */
    parts: {request: number; input: number; structure: number; layout: number; content: number; floor: number};
    /** The view the operation lays out (not for an overview). */
    view?: {nodes: number; edges: number; open: number};
    source: {nodes: number; edges: number; heap: number};
    /** Layouts held at the same time (a refinement's threads). */
    jobs: number;
    /** The version of the model and its coefficients. */
    model: number;
  };
}

/** Provisional (#912): the counts of a graph that is not imported yet. */
export interface EstimateCounts {
  nodes: number;
  edges?: number;
  /** Property columns held on every node (an upper bound where they are sparse). */
  columns?: number;
  /** Lens definitions over the source. */
  lenses?: number;
  /** The mean length of an id in bytes; default 24. */
  idBytes?: number;
}

/**
 * Provisional (#912): the memory of an import, estimated from counts alone. `residentBytes` is what the session holds after the
 * import (the `memory` total, not the process's RSS), `peakBytes` the highest heap during it, the request text included. The
 * `High` figures are the model scaled to the highest of 28 measured imports (measured over model 0.78 to 1.64 resident, 0.86 to
 * 1.73 peak): use them to admit work. Fitted natively; the answer is the same on every target. See
 * `benchmarks/results/memory-estimate-912-20261217.md` for the error per dataset and what the bounds do not cover.
 */
export interface ImportCountsEstimate {
  ok: true;
  estimate: {
    kind: 'counts';
    counts: Required<EstimateCounts>;
    residentBytes: number;
    peakBytes: number;
    residentBytesHigh: number;
    peakBytesHigh: number;
    /** The version of the counts model. */
    model: number;
  };
}

/** Provisional (#886): the ids of one kind of item that were added, changed and removed since a revision. */
export interface ChangeMarkIds {added: string[]; changed: string[]; removed: string[]}
/** Provisional (#886): the marks of `changesSince(sequence, {marks: true})`. */
export interface ChangeMarks {nodes: ChangeMarkIds; edges: ChangeMarkIds}

/** Provisional (ADR 0023, R2): one change group: a patch of the structure, a payload of the content, or both. */
export interface ChangeGroup {
  patch?: GraphPatch;
  payload?: Omit<PayloadChange, 'expectedContentRevision'>;
  expectedSequence?: number;
  /** Provisional (#294): `'defer'` applies the patch to the graph at once and leaves the layout pending (resident sessions). */
  layout?: 'defer' | 'now';
}

/** Provisional (#497): what a batch `write` records: a patch and a JSON Merge Patch (RFC 7386) per entity's properties; all of it or nothing. */
export interface BatchWrite {
  patch?: GraphPatch;
  payload?: {nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>};
}

/** Provisional (#497): the net change of a commit, as the batch applied it (the exact difference against the start state). */
export interface BatchNet {
  patch?: GraphPatch;
  payload?: {nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>};
  counts: {nodesCreated?: number; nodesRemoved?: number; nodesChanged?: number; edgesCreated?: number; edgesRemoved?: number;
    payloadNodes?: number; payloadEdges?: number; bytes?: number; [key: string]: number | undefined};
}

/** Provisional (#497): what the answers of the batch calls carry in `batch`. */
export interface BatchInfo {
  open?: boolean;
  startRevision?: number;
  startContentRevision?: number;
  writes?: number;
  /** Provisional (#509): the limits `begin` was given. */
  maxWrites?: number;
  maxBytes?: number;
  touchedNodes?: number;
  touchedEdges?: number;
  touchedPayloads?: number;
  aborted?: boolean;
  committed?: boolean;
  /** A commit whose net change was empty: no revision was made. */
  empty?: boolean;
  /** The revision after the commit. */
  revision?: number;
  net?: BatchNet;
  [key: string]: unknown;
}

/**
 * Provisional (#497): the answer of a batch call. `stale` (a commit against another revision than the batch began at, the batch stays open; or a
 * `begin` at an old `expectedRevision`, no batch opened) and `lost` (the engine session was rebuilt, evicted or lost, with or without
 * `recovery`; the batch is gone and nothing of it was applied) are set on a refusal.
 */
export type BatchAnswer = (SessionResult & {batch?: BatchInfo; sequence?: number; contentRevision?: number}) & {lost?: true};

/** Provisional (#497): the batch writer of a resident session. */
export interface SessionBatch {
  /**
   * Opens a batch at `expectedRevision` (default: the session's revision now); refused when one is open. Provisional (#509):
   * `maxWrites` and `maxBytes` (the overlay's estimated heap, the figure that counts in the session's weight) limit the batch; a `write`
   * over a limit answers `{ok: false, error: 'batchTooLarge', limit, max, wanted, writes, bytes}` and the batch stays as it was.
   */
  begin(init?: {expectedRevision?: number; maxWrites?: number; maxBytes?: number}): Promise<BatchAnswer>;
  /** Records writes against the batch (nothing is applied until `commit`). */
  write(write: BatchWrite): Promise<BatchAnswer>;
  /** Applies the net change as one change: one revision, one change-log group. `batch.net` is the net change. */
  commit(init?: {layout?: 'defer' | 'now'; scene?: false}): Promise<BatchAnswer>;
  /** Drops the batch; the session is as it was. */
  abort(): Promise<BatchAnswer>;
  /** The bulk property patch (outside a batch): one content revision, no layout, no structure change. */
  properties(merge: {nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>}): Promise<BatchAnswer>;
}

/** Provisional (#277): the complete properties of a new revision, as `content` answers them. */
export interface DiffProperties {
  nodes?: Record<string, Record<string, unknown>>;
  edges?: Record<string, Record<string, unknown>>;
}

/** Provisional (#277): what `diff` found. `snapshot` (the new state) and `sequence` are there only when it was applied. */
export interface DiffAnswer {
  ok: true;
  /** The patch that leads from the session's source graph to the new revision (empty object: no structural change). */
  patch: GraphPatch;
  /** The `payload` change that leads to the new properties, when they were given and differ. */
  payload?: Omit<PayloadChange, 'expectedContentRevision'>;
  /** False when the patch cannot carry the difference (ports, edge ports, buses, direction/strategy/routing constraints, the order of membership dimensions) or when the session's import was bounded (a `limit` that dropped nodes): import the revision again. */
  expressible: boolean;
  reasons: string[];
  /** Nothing differs. */
  empty: boolean;
  applied: boolean;
  /** Provisional (#250): present (true) when nothing was applied as a patch but the session changed all the same: a payload that only completed the marks of what the host loaded. */
  changed?: boolean;
  nodes: {added: number; removed: number; changed: number; rewritten: number};
  edges: {added: number; removed: number; changed: number; rewritten: number};
  memberships: boolean;
  properties: {nodesSet: number; edgesSet: number; nodesUnset: number; edgesUnset: number};
  /** Edges of the new revision without a target: left out, as an import leaves them out. */
  omittedUnresolvedEdges: number;
  snapshot?: SessionResult['snapshot'];
  sequence?: number;
  contentRevision?: number;
}

/** The content's revision and counts after a change; ids the structure does not have are kept and counted. */
export interface PayloadAnswer {
  ok: true;
  contentRevision: number;
  nodes: number;
  edges: number;
  keys: string[];
  unknownNodes: number;
  unknownEdges: number;
}

/** Provisional: a look into a container (`peek`): its contents as a scene, and the border edges per child shown. */
export interface PeekAnswer {
  nodeId: string;
  children: number;
  shown: number;
  omitted: number;
  external: Record<string, {incoming: number; outgoing: number}>;
  scene: Scene;
}

/** What `details` asks about: a node, or an edge (a drawn line or an edge of the source graph). */
export type DetailTarget = ({nodeId: string; edgeId?: never} | {edgeId: string; nodeId?: never}) & {
  /** Provisional (#647, ADR 0049 section 3a): answer only from this payload revision, else `{ok: false, error: 'stale', contentRevision}`. */
  expectedContentRevision?: number;
};

/** The answer of a read-only request (`trace`, `neighbourhood`): its fields beside `ok: true`, or the error. */
/**
 * Provisional (#353): the work budget and cancel of a read. `maxSteps` bounds the call in deterministic steps (`find`: nodes looked
 * at; `details`: nodes below the node and edges a line is checked for; `neighbourhood`: edge ends of the levels expanded; `trace`: edge ends of the nodes the search expands);
 * beyond it the call fails with `... stopped after N steps (the work budget is M)`, or with `overBudget: 'answer'` answers what
 * the budget allowed with `truncated: true` (`false` when it was enough; the same answer for a given budget). Without
 * `maxSteps` the answer is the one it always was. `signal` cancels the call: it answers `{ok: false, cancelled: true, error:
 * 'cancelled'}` and the session is as it was. A native session stops the read between its steps; a worker or a backend drops
 * the answer (the call still runs to its end there); a WASM engine on the calling thread cannot be interrupted, so the aborted
 * signal only discards the answer.
 */
export interface BudgetInit {
  maxSteps?: number;
  overBudget?: 'error' | 'answer';
  signal?: AbortSignal;
}

/** Provisional (ADR 0021, M5b): what a query is given besides its text. */
export interface QueryInit {
  /** Provisional (#353): cancels the call, see {@link BudgetInit}. */
  signal?: AbortSignal;
  /** The values of the `$name` parameters (JSON values; an object is a map). */
  params?: Record<string, unknown>;
  /** Also map the answer onto the current view (`shown`); costs a few milliseconds on a large view. */
  view?: boolean;
  /** Execution limits (steps of work, rows held, hops of an unbounded `*`). */
  maxSteps?: number;
  maxRows?: number;
  maxHops?: number;
  /**
   * Provisional (#351): `'answer'` answers with the rows found so far and `truncated: true` when the work budget
   * (`maxSteps`) or the rows limit (`maxRows`) runs out in an expansion (a variable-length or a one-hop step) of the main
   * pipeline, instead of the limit error (`'error'`, the default). The operations after the cut run within one further
   * allowance: the whole query is then bounded by three times `maxSteps`. Only the first cut is made; the hop limit and a
   * budget that runs out elsewhere (another operation, inside an `EXISTS`) stay errors.
   */
  overBudget?: 'error' | 'answer';
  /** Provisional (#411): the query runs and the answer carries `plan`, the text of the plan (operators, the way each variable-length step and seek goes, why a fast path was not taken). */
  plan?: boolean;
  /** Provisional (#411): the plan only, nothing runs (the same as starting the query with `EXPLAIN`): `explain: true`, `plan`, no rows. */
  explain?: boolean;
  /** Provisional (#278): see {@link DemandInit}. */
  maxDemand?: number;
  maxDemandIds?: number;
  round?: number;
  /**
   * Provisional (ADR 0044, stage 8a): on a scope session, a query that reads the edges of a stub answers a
   * {@link StructureDemandAnswer} instead of reading the members only; `maxDemand` is the most ids one demand may name
   * (default 10 000; stage 8b adds `maxRounds` and `maxOverlay`). Without a scope session it changes nothing.
   * A `complete: true` answer has the rows of the full graph **up to row order and tie-breaks**: the overlay orders nodes and
   * edges by id, the full graph by store order, so row order, `LIMIT` without `ORDER BY`, `collect()`, `head()` and the path
   * `shortestPath` picks may differ. A query needs a total `ORDER BY` for an identical sequence. `explain` with `demand` is
   * refused.
   */
  demand?: {
    structure: true;
    maxDemand?: number;
    /**
     * Provisional (ADR 0044 addendum, the first page): `'page'` answers a demand over `maxDemand` with its first `maxDemand` ids
     * (in id order) instead of `demandTooLarge`; the answer is marked incomplete (`reason: 'demandSize'`, `page`). `'refuse'`
     * (default) is today's refusal. In page mode `maxDemand` defaults to 1 000 (not 10 000). `leftOut`, `after` and `maxLeftOut`
     * need `'page'`. The host drives the loop itself: `session.js` has no helper for `leftOut` yet (`queryWith` is stage 8f).
     */
    onTooLarge?: 'refuse' | 'page';
    /**
     * The `demand.leftOut` of the last demand answer of the page: send it back, unchanged, with the next round. `storeRevision` and
     * `q` are required: a token without them, or of another query, is an error; another store revision is `stale`.
     */
    leftOut?: ScopePageLeftOut;
    /** The `page.next` of a marked answer, for the next page (a larger part, not a slice); same rules as `leftOut`. */
    after?: ScopePageNext;
    /** The most ids a left-out set may hold (default 10 000; also at most 1 MiB of ids); over it: `leftOutTooLarge`. */
    maxLeftOut?: number;
    /**
     * Provisional (ADR 0052): opt in to query continuation in the store and to the `progress` record. A walk the engine can lower
     * (`-[:T*1..n]->` or `<-[...]-` whose far end is used as a set) is then offered as `demand.continue`; without the key nothing changes.
     */
    continuation?: true;
  };
  /**
   * Provisional (ADR 0052): the rows the store gave for `demand.continue`, with its token; see {@link ContinuedRows}. Send it with
   * every later round of the same query (the blocks for the row ids), until the answer.
   */
  continued?: ContinuedRows;
  /** With `demand`: the adjacency blocks the host loaded so far (all of them, every round); they serve this request only. */
  blocks?: ScopeBlock[];
  /**
   * With `demand`: the store revision the session reads (a request or a block of another is refused as `stale`). A request
   * without it and without blocks is read against the session's revision; send it with every round.
   */
  storeRevision?: number | string;
}

/**
 * Provisional (ADR 0044, stage 8a): the answer of a query on a scope session that demands its frontier: the run read the edges of
 * these stubs (and named these ids), which the session does not hold. Load the blocks (`loadBlocks`, ADR 0042) and ask again with
 * all blocks and `round: demand.round`. The rows of that run are not an answer. More than `demand.maxDemand` ids is
 * `{ok: false, error: 'demandTooLarge', demandSize, maxDemand}`.
 */
export interface StructureDemandAnswer {
  ok: false;
  error: 'demand';
  demand: ScopeDemand;
  /** Provisional (ADR 0052), with `demand.continuation`: where the query stands. */
  progress?: QueryProgress;
  /** The ids demanded. */
  demandSize: number;
  /** The steps of work the discarded run counted. */
  steps: number;
}

/** Provisional (ADR 0039, step 1): what `queryWrite` is given besides its text. */
export interface QueryWriteInit {
  /** Cancels the call, see {@link BudgetInit}. */
  signal?: AbortSignal;
  /** The values of the `$name` parameters. */
  params?: Record<string, unknown>;
  /** Apply the change in the same call (resident sessions only). Default false: only the change is answered. */
  apply?: boolean;
  /** The change log's sequence the host read at; a stale one is refused, for the answer and for `apply`. */
  expectedSequence?: number;
  /** Ids of created elements without an `id` of their own are `{idPrefix}-n{k}` and `{idPrefix}-e{k}`; default `w{sequence}`. */
  idPrefix?: string;
  /** Execution limits of the read part, and the most elements (created, set, removed) the query may describe (default 10000). */
  maxSteps?: number;
  maxRows?: number;
  maxWrites?: number;
  /** `'defer'` applies the patch and leaves the layout pending, as for `patch`. */
  layout?: 'defer' | 'now';
}

/** Provisional (ADR 0039, step 1): what `queryWrite` answers. */
export interface QueryWriteAnswer extends SessionResult {
  /** The change the query describes, in the parts `change` takes; absent parts are empty. */
  change?: ChangeGroup;
  /** Cypher's counters. A property set counts every assignment, also one that leaves the value as it was. */
  counters?: {nodesCreated: number; relationshipsCreated: number; propertiesSet: number; nodesDeleted: number; relationshipsDeleted: number};
  /** Every node and edge the change removes (the subtrees and edges of deleted nodes included). */
  removed?: {nodes: string[]; edges: string[]};
  /** Whether the change was applied (a query that changes nothing is not). */
  applied?: boolean;
  /** The change log's sequence: the token the change was read at, or, when applied, the new entry's. */
  sequence?: number;
  contentRevision?: number;
}

/**
 * A value in a row of a query answer: a JSON value or a list. Every object is tagged: a node is `{node: id}`, an edge
 * `{edge: id}`, a map `{map: {key: value}}`.
 */
export type QueryValue =
  | null
  | boolean
  | number
  | string
  | {node: string}
  | {edge: string}
  | {map: {[key: string]: QueryValue}}
  | QueryValue[];

/** Provisional (ADR 0021, M5b): the answer of a query. */
export interface QueryAnswer {
  columns: string[];
  rows: QueryValue[][];
  rowCount: number;
  /** The ids of the nodes and edges in the rows, once each, in the order they first appear. */
  nodes: string[];
  edges: string[];
  /** What the query could see: the session's source graph (resolved edges only). */
  graph: {nodes: number; edges: number};
  /** The content's revision, when the session has content. */
  contentRevision?: number;
  /** Provisional (ADR 0052), with `demand.continuation` on a scope session: where the query stands (`phase: 'done'`, or `'resume'` for a page). */
  progress?: QueryProgress;
  /** Provisional (ADR 0052), with `demand.continuation`: which path ran; `used: false` says why (`notLifted`, `blocks`, `noWalk`). */
  continuation?: {used: boolean; reason?: 'notLifted' | 'blocks' | 'noWalk'};
  /** Content for ids the graph does not have (kept, ignored by the query). */
  ignoredContent?: number;
  /** Provisional (#411): with `plan: true`, `explain: true` or a query that starts with `EXPLAIN`: the plan as text, one operator per line, indented by nesting; deterministic (the same natively and in WASM). */
  plan?: string;
  /** Provisional (#411): with `plan: true`, the steps of work the run counted (deterministic; the measure `maxSteps` limits). */
  steps?: number;
  /** Provisional (#411): `true` when only the plan was asked for (nothing ran; `rows` is empty). */
  explain?: boolean;
  /** Only with `overBudget: 'answer'`: whether the rows are partial because a limit ran out (see {@link QueryInit}). */
  truncated?: boolean;
  /** Only with `overBudget: 'answer'` and only when true (#406): the rows are complete, but the query needed more than `maxSteps`. Never together with `truncated: true`. */
  exceededBudget?: boolean;
  /** Content values the query layer has no type for (an integer beyond 64 bits), read as null. */
  skippedValues?: number;
  /** With `view: true`: the box that shows each node and the drawn line that carries each edge (null when none). */
  shown?: {nodes: Record<string, string | null>; edges: Record<string, string | null>};
}

export type ReadAnswer<T> = ({ok: true} & T & {completeness?: ScopeCompleteness}) | {ok: false; error: string};

/** Provisional (ADR 0044 addendum): the ids a page left out of its demand, carried between the rounds of the page. */
export interface ScopePageLeftOut {
  n: number;
  ids: string[];
  /** The store revision the set was made at: required in a request. */
  storeRevision: number | string;
  /** A hash of the query text the set was made for: required in a request. */
  q: string;
}

/** Provisional (ADR 0044 addendum): the cursor of the next page. */
export interface ScopePageNext {
  n: number;
  /** The store revision the page was made at: required in a request. */
  storeRevision: number | string;
  /** A hash of the query text: required in a request. */
  q: string;
}

/**
 * Provisional (#448, ADR 0043 step 2): on the reads (`neighbourhood`, `details`, `find`, `trace`, `query`) of a session opened on a
 * scope (`openScope`): whether the answer is complete or cut by the scope's boundary. Absent in a full session.
 */
export interface ScopeCompleteness {
  complete: boolean;
  /** The store revision the session reads. */
  storeRevision: number | string;
  /**
   * `boundary`: a member the walk reached has an edge across the cut; `scope`: the answer reads the whole scope and it has a cut.
   * Provisional (ADR 0044, 8a), on a query with `demand: {structure: true}`: `scan` (the query scans nodes no id names, so the rows
   * are those of the nodes the session holds, `rows: 'subset'`) or `properties` (the query read a property of a node outside the
   * scope, which is not the session's content).
   */
  reason?: 'boundary' | 'scope' | 'scan' | 'properties' | 'demandSize';
  /**
   * Provisional (ADR 0044, 8a and the first page): with `reason: 'scan'` or `'demandSize'`: `subset` (a plan with no aggregation, `OPTIONAL MATCH`, `LIMIT`, `SKIP`,
   * `shortestPath` or `EXISTS`: every row is one of the full graph's) or `unknown` (any other plan: nothing is claimed about
   * the rows; stage 8c refuses or demands it). A page that also read a property outside the session is always `unknown`.
   */
  rows?: 'subset' | 'unknown';
  /** Provisional (ADR 0044 addendum): when a page has two reasons (`['demandSize', 'properties']`), both; `reason` is the first. */
  reasons?: Array<'demandSize' | 'properties'>;
  /**
   * Provisional (ADR 0044 addendum): with `demand.onTooLarge: 'page'`. `left` ids were left out of the page and read as open ends
   * (`leftIds`: the first 32); `next` is the cursor for `demand.after`. Absent `left` ids, `{n, left: 0}` on a later page.
   */
  page?: {n: number; left: number; limit?: number; leftIds?: string[]; next?: ScopePageNext};
  /** Provisional (ADR 0044, 8a): the round of the request (the rounds of demand before it). */
  rounds?: number;
  /** Provisional (ADR 0044, 8a): what the request's blocks carry. */
  loaded?: {nodes: number; edges: number};
  /** The number of cut edges (open ends) the answer touches. */
  openEnds?: number;
  /** The members that have them. */
  boundaryNodes?: string[];
  boundary?: ScopeBoundaryEdge[];
}

/** Provisional (#448): the completeness `openScope` and `expandScope` state: `complete` only without a stub and a boundary edge. */
export interface ScopeOpenCompleteness {
  complete: boolean;
  reason?: 'frontier' | 'stubs';
  stubs: number;
  boundary: number;
}

/** Provisional (#448): an edge with exactly one end in the scope. */
export interface ScopeBoundaryEdge {
  edge: string;
  kind: string;
  source: string;
  target?: string;
  member: string;
  /** The member's side: `out` if the member is the source. */
  direction: 'out' | 'in';
  /** `stub`: the other end exists outside the scope; `unresolved`: the store does not have it; `noTarget`: the edge has none. */
  end: 'stub' | 'unresolved' | 'noTarget';
  other?: string;
  weight?: number;
}

/** Provisional (#448): a node outside the scope whose identity is known (never a node of the graph, never drawn as a node). */
export interface ScopeStub {
  id: string;
  kind: string;
  label: string;
  parentId?: string | null;
  reasons: Array<'boundary' | 'ancestor'>;
  adjacency: {out: 'notLoaded'; in: 'notLoaded'};
}

/** Provisional (#448): the scope `openScope` resolves; only `neighbourhood` exists. */
/** A scope of `openScope` (ADR 0043): a neighbourhood, a containment subtree or the nodes of some kinds. Other keys are refused. */
export type ScopeSpec = NeighbourhoodScope | SubtreeScope | LabelsScope;

export interface NeighbourhoodScope {
  kind: 'neighbourhood';
  anchors: string[];
  /** At most 16. */
  hops: number;
  direction?: 'out' | 'in' | 'both';
  edgeTypes?: string[];
}

/** Provisional (step 5a): `root` and its containment descendants, to `depth` levels below it (all of them without `depth`; at most 65,536). */
export interface SubtreeScope {
  kind: 'subtree';
  root: string;
  depth?: number | null;
}

/**
 * Provisional (step 5b): the nodes of `kinds` (at least one); with `anchors` (not empty), those within `hops` of them (default 1,
 * at most 16). A labels scope has no direction or edge types.
 */
export interface LabelsScope {
  kind: 'labels';
  kinds: string[];
  anchors?: string[] | null;
  hops?: number | null;
}

/** What a demand of the scope operations asks for: the adjacency of `ids`, answered by one block per demand (`referenceBlocks`). */
export interface ScopeDemand {
  blocks: ScopeDemandBlock[];
  round: number;
  /**
   * Provisional (ADR 0052), with `demand.continuation`: the walk the store can run instead of the blocks (offered in the first round
   * only). A host with the capability calls its adapter's `continue(plan, {revision: token.storeRevision, limit, after})` and repeats
   * the query with `continued`; any other host loads `blocks` and ignores this.
   */
  continue?: ContinueStep;
  /** Provisional (ADR 0044 addendum), a query with `demand.onTooLarge: 'page'`: the ids left out so far; send it back as `demand.leftOut`. */
  leftOut?: ScopePageLeftOut;
}

/**
 * One block a demand asks for: the adjacency of `ids` (with `children: true`, a subtree scope, also their certified containment
 * children), or (a labels scope) the nodes of `kinds`, `limit` at a time, after the last id loaded per kind.
 */
export type ScopeDemandBlock =
  | {on: 'adjacency'; ids: string[]; direction: 'both'; children?: true}
  | {on: 'kind'; kinds: string[]; limit: number; after?: Record<string, string>}
  | ScopeSubtreeDemandBlock;

/** A block as the host's `loadBlocks` answers it: adjacency (with children when asked) or the nodes of some kinds. Opaque to the session. */
export type ScopeBlock = ScopeAdjacencyBlock | ScopeKindBlock | ScopeSubtreeBlock;

/**
 * Provisional (#448): an adjacency block, as the host's `loadBlocks` answers it (ADR 0043 step 1: it certifies itself:
 * `complete`, `counts` for every id, `missing` for what the store does not have). Opaque to the session.
 */
export interface ScopeAdjacencyBlock {
  on: 'adjacency';
  ids: string[];
  direction: 'both';
  revision: number | string;
  complete: true;
  nodes: unknown[];
  edges: unknown[];
  counts: Record<string, {out: number; in: number}>;
  missing: string[];
  /** Asked with `children: true` (step 5a): the containment children of each id that exists, and their number. */
  children?: Record<string, string[]>;
  childCounts?: Record<string, number>;
}

/** Provisional (step 5b): the nodes of `kinds` (with their ancestors), a page per kind; `more` names the kinds with more to load. */
export interface ScopeKindBlock {
  on: 'kind';
  kinds: string[];
  revision: number | string;
  complete: true;
  nodes: unknown[];
  kindCounts: Record<string, number>;
  byKind: Record<string, string[]>;
  more?: string[];
}

/**
 * Provisional (#765, ADR 0043 addendum): the demand for a whole subtree in one block, made only when the request announces
 * `subtreeBlocks: true`. `depth` levels below `root` (all of them when absent).
 */
export interface ScopeSubtreeDemandBlock {
  on: 'subtree';
  root: string;
  depth?: number;
  /**
   * The most ids the block may have (the tighter of the view limit and the budget's nodes; absent: no bound). A host must not answer
   * a block over it: it answers `{ok: false, error: 'tooLarge'}`; one that arrives anyway is refused (`viewLimit`, `budget`).
   */
  limit?: number;
}

/**
 * Provisional (#765): the answer to a {@link ScopeSubtreeDemandBlock}: an adjacency block with the containment children, whose
 * `ids` are exactly the root and its descendants down to `depth`. `childCounts` and `children` are certified for every id (those of the
 * last level too); `nodes` also holds the children of the last level and the ancestors of all of them. Refused as `blockMismatch`
 * when it is not complete or its ids are not that subtree, as `stale` when it is of another store revision.
 */
export interface ScopeSubtreeBlock {
  on: 'subtree';
  root: string;
  depth?: number;
  ids: string[];
  direction: 'both';
  revision: number | string;
  complete: true;
  nodes: unknown[];
  edges: unknown[];
  counts: Record<string, {out: number; in: number}>;
  missing: string[];
  childCounts: Record<string, number>;
  children: Record<string, string[]>;
}

/** What a host's `loadBlocks(demand)` gives back: blocks, or the answer of `referenceBlocks` (`{ok, blocks}`). */
export type LoadBlocks = (demand: ScopeDemand, context: {round: number; revision?: number | string; signal?: AbortSignal}) =>
  ScopeBlocks | Promise<ScopeBlocks>;
export type ScopeBlocks = ScopeBlock[] | {ok: true; blocks: ScopeBlock[]} | {ok: false; error: string};

/** Provisional (#448): what the scope operations take besides their request. */
export interface ScopeInit {
  /** The blocks the host holds (all of them, every round). */
  blocks?: ScopeBlock[];
  /** The `round` of the last demand. */
  round?: number;
  /** A demand over this many ids loads nothing (`demandTooLarge`); default 10000. */
  maxDemand?: number;
  /** The store revision the blocks are of (a block of another one is refused as `stale`). */
  revision?: number | string;
  /**
   * Provisional (#765): the host answers blocks `on: 'subtree'`. The engine then demands a whole subtree (`depth` levels) in one round
   * instead of one containment level a round; without it the demand is the level-by-level one, unchanged. Send it on every request:
   * the engine keeps nothing between them, so an `expandScope` without it demands level by level. A block must answer exactly the
   * `root` and `depth` demanded (another is `blockMismatch`).
   */
  subtreeBlocks?: boolean;
  /** The revision the host knows to be current; another than the session's is refused as `stale`. */
  storeRevision?: number | string;
  /**
   * Provisional (ADR 0049 section 3, display fields of a lens): the keys to show per kind, `{nodes?: {kind: [key]}, edges?: {kind: [key]}}`.
   * Stateless: the request names them every time. The scene of the answer then has `fields: {values, missing}` on the nodes and
   * routes of those kinds (`SceneFields` in `@arqlet/contracts`). A key that is not loaded is in `missing`, and the same `ok` answer
   * carries `demand: {columns, rows, round}` for it: the client does not load it. The host loads it with `payload({set, loaded})` and
   * asks again (with that `round`). Absent: nothing changes in the answer.
   */
  fields?: SceneFieldsRequest;
  signal?: AbortSignal;
}

/**
 * Provisional (ADR 0049 section 3): the display fields a request names, per kind of node and of edge. The keys are content keys:
 * `id`, `kind`, `label`, `parentId` and `weight` are reserved (see `PayloadChange`), so a payload cannot hold them as fields.
 */
export interface SceneFieldsRequest {
  nodes?: Record<string, string[]>;
  edges?: Record<string, string[]>;
}

/** Provisional (#448): `ScopeInit` for the `...With` methods, which hold the blocks and the round themselves. */
export interface ScopeLoopInit extends Omit<ScopeInit, 'blocks' | 'round'> {
  /** The most demand rounds (default 20; a scope of `h` hops needs `h + 1`); beyond it `{ok: false, error: 'demandRounds'}`. */
  maxRounds?: number;
}

/** Provisional (#448): the request of `openScope`. */
export interface OpenScopeInit extends ScopeInit {
  /** Layout options of the import; `appearance: {openEnds: 'unresolved' | 'all'}` draws the open ends (`scene.openEnds`; at `'all'` the stubs of the scope as nodes, listed in `scene.stubs`); `'hidden'` is the default. */
  options?: Record<string, unknown>;
  layout?: 'defer';
  scene?: false;
  /** Provisional (#605): the form the session's whole graph is held in (a scope session holds its members flat whatever is asked; `memory` says so). */
  graphForm?: GraphForm;
  /** Provisional (ADR 0043 step 6d): a one-hop expansion at a hub over `above` new members answers the first `page` of them, with `page.next`. On by default (above 500, page 250); `false` turns it off. */
  autoPage?: boolean | {above?: number; page?: number};
  /**
   * Provisional (#618, ADR 0043 step 6): a memory budget in model units (at least one key). Beyond it the session evicts the farthest
   * members that are not pinned in the same change; a declared scope that does not fit is refused (`budget`). Kept in the answers.
   */
  budget?: ScopeBudget;
  /**
   * Provisional (ADR 0049 section 3): a byte budget for the payload (properties of nodes and edges) in the portable model, a whole
   * number of at least 1; absent: unbounded. The session loads its payload on demand (`payload` with `loaded`), and after each
   * answer of a `query` that has rows it evicts the least recently read elements (ties: nodes first, then by id) until the payload
   * is within the budget; a later read demands them again. The structure is not touched. Kept in the answer.
   */
  payloadBudget?: number;
}

/** Provisional (#618): the budget of a scope session, in nodes and/or model bytes (not a heap measurement). */
export interface ScopeBudget {
  nodes?: number;
  bytes?: number;
}

/** Provisional (#448): what a scope operation reports besides the session's state. */
export interface ScopeResult extends SessionResult {
  ok: true;
  /** The session's revision and layout version after the step. */
  revision?: number;
  layoutVersion?: number;
  /** The canonical scope, its canonical text, and the store revision it is read at. */
  scope?: ScopeSpec;
  scopeKey?: string;
  storeRevision?: number | string;
  completeness?: ScopeOpenCompleteness;
  stubs?: ScopeStub[];
  boundary?: ScopeBoundaryEdge[];
  boundaryCounts?: Array<{node: string; direction: 'out' | 'in'; end: string; count: number}>;
  reparented?: Array<{id: string; parentId: string}>;
  rounds?: number;
  /** Provisional (#693, ADR 0051): `openScope` with `open` over 1,000 members or more drew the lens by default with lifted edges and a node budget (the scene may be coarse); present only when a default applied. */
  scopeDefault?: {members: number; threshold: number; liftEdges?: true; nodes?: number};
  /** `expandScope`: false when it reached nothing new (nothing changed); such an answer carries no `snapshot`: read `session.snapshot` or `exportSnapshot()`. */
  expanded?: boolean;
  added?: {nodes: number; edges: number};
  /** The budget the scope was opened with, and its size now (`openScope`, `expandScope`, `evictScope`, `refreshScope` of a session with a budget). */
  budget?: ScopeBudget;
  /** The payload budget the scope was opened with (`openScope`). */
  payloadBudget?: number;
  /** Provisional (ADR 0049 section 3): with `fields`, the keys the scene marks `missing`, demanded in this `ok` answer: load them with `payload` and ask again. */
  demand?: Demand;
  demandSize?: number;
  scopeSize?: {nodes: number; bytes: number};
  /** The ids that went back to stubs (sorted); `evictScope` always has it, the others only when members went. */
  evicted?: string[];
  /** `evictScope`: the ids asked for that are no members. */
  absent?: string[];
  /** `refreshScope`: true when the session now reads at the new store revision, false when it already did (nothing was applied). */
  refreshed?: boolean;
  /** `refreshScope`: false when nothing the session holds changed except the store revision it reads at. */
  changed?: boolean;
  /** `refreshScope`: the store revision the session read at before. */
  previousStoreRevision?: number | string;
  /** `refreshScope`: what the refresh changed among the members and the edges among them (as the `diff` operation counts it). */
  diff?: {nodes: {added: number; removed: number; changed: number}; edges: {added: number; removed: number; changed: number}};
  /** `refreshScope` of a session that was expanded or evicted: the ids that were members and are no longer (expansions are forgotten). */
  released?: string[];
  /** `expandScope` with `limit` (#584, provisional): the page it brought. */
  page?: ScopePage;
}

/** Provisional (#584): the page of a paged `expandScope`. */
export interface ScopePage {
  limit: number;
  after?: string;
  /** The cursor of the next page (the id of the last edge consumed), or null when there is none. Send it as `after`. */
  next: string | null;
  /** The store revision the page was built against: send it back as `storeRevision` with `after`. */
  storeRevision: number | string;
  /** New members beyond this page. */
  remaining: number;
  /** The edges of `at` that still lead to a node that is no member, by node, direction and edge type. */
  unloaded: Array<{node: string; direction: 'out' | 'in'; type: string; count: number}>;
}

/** Provisional (#448): a scope operation answers with its result, or asks for blocks (`demand`), or is refused. */
export type ScopeAnswer = ScopeResult | ScopeDemandAnswer;

export interface ScopeDemandAnswer {
  ok: false;
  /** `demand`: load `demand` and repeat; `expansionTooLarge` (#584: `maxNew` refused the step; see `wanted`, `limit`, `boundaryCounts`), `demandTooLarge`, `stale`, `blockMismatch`, `unknownAnchor`, `scope`, `demandRounds` (the loop's cap), others as the engine words them. */
  error: string;
  demand?: ScopeDemand;
  demandSize?: number;
  maxDemand?: number;
  maxRounds?: number;
  storeRevision?: number | string;
  /**
   * Provisional (#598), `viewLimit`: the scope has `wanted` members, at least (`atLeast: true`) or exactly (false), over `limit`
   * (the view limit). For `budget` the same keys as step 6 (`budget`, `pinned`, `wanted: {nodes, bytes}`, with `bytes: null` in an
   * early refusal) and `atLeast`. Refused as soon as the blocks in hand show it, before the next level is asked for; nothing is
   * applied.
   */
  wanted?: number | {nodes: number; bytes: number | null};
  atLeast?: boolean;
  /** `viewLimit`: the view limit. `expansionTooLarge`: the request's `maxNew` (it caps only the first hop); then `wanted` is the number of new members the step would bring. */
  limit?: number;
  /** `expansionTooLarge`: the edges of `at` that lead to a node that is no member, by node, direction and edge type. */
  boundaryCounts?: Array<{node: string; direction: 'out' | 'in'; type: string; count: number}>;
  message?: string;
  /**
   * `evictScope` (#618): `pinned` is the list of the declared-scope members the request named (error `pinned`), or, for the
   * refusal `budget`, the size of the pinned part `{members, nodes, bytes}`.
   */
  pinned?: string[] | {members: number; nodes: number; bytes: number};
  /** `budget`: the budget the session holds (`openScope`, `expandScope`, `evictScope`, `refreshScope`). */
  budget?: ScopeBudget;
}

/** Provisional (#448): the request of `expandScope`. */
export interface ExpandScopeRequest {
  /** The nodes to expand from (members, stubs, or any id of the store); default the frontier. */
  at?: string[];
  /** How far (default 0: the nodes of `at` join themselves). */
  hops?: number;
  /** `k` more hops from the declared anchors; then no `at` and no `hops`. */
  moreHops?: number;
  /** A subtree scope: the levels below each node of `at` (default 0), or with `moreDepth` none of them. */
  depth?: number;
  /** A subtree scope: `k` more levels below the declared root; then no `at` and no `depth`. */
  moreDepth?: number;
  direction?: 'out' | 'in' | 'both';
  edgeTypes?: string[];
  /**
   * `fresh`: lay the larger scope out anew instead of the patch path. `defer` (provisional, #598): the patch path, with the
   * layout left for the first request that needs the drawing (`scene`, `layout`, ...); with it the answer has no scene and says
   * `snapshot.layoutPending: true` (not a field of the answer itself). The session mode `layoutMode: 'onDemand'` does the same without the option.
   */
  layout?: 'fresh' | 'defer';
  /** `false` leaves the scene out of the answer. */
  scene?: false;
  /** Provisional (#584): at most this many new members of the first hop, by edge id; needs `hops: 1`. */
  limit?: number;
  /** The `page.next` of the page before; needs `limit`, and the `storeRevision` of that page sent back (`ScopeInit.storeRevision`). */
  after?: string;
  /** Refuse (`expansionTooLarge`, nothing applied) a step whose first hop would bring more new members than this. */
  maxNew?: number;
}

/** Provisional (#618): the request of `evictScope`: `keep` or `drop` (one of them), as ADR 0043 step 6 states. */
export type EvictScopeRequest = ({keep: string[]; drop?: never} | {drop: string[]; keep?: never}) & EvictScopeOptions;

export interface EvictScopeOptions {
  layout?: 'patch' | 'fresh' | 'defer';
  scene?: false;
  expectedRevision?: number;
  expectedLayoutVersion?: number;
}
/* `keep`: everything that is not in the declared scope, in `keep` or an ancestor of those goes. `drop`: exactly these members go;
   one of the declared scope is refused as `pinned`. */

/** Provisional (#585): the request of `refreshScope` (besides the `storeRevision` it is given). */
export interface RefreshScopeRequest {
  /**
   * `fresh`: lay the members out anew (the scene equals a scope opened fresh) instead of applying the diff through the patch path.
   * `defer`: the patch path with the layout left pending (the answer has no scene and says `layoutPending`; the first request that
   * needs the drawing lays it out).
   */
  layout?: 'patch' | 'fresh' | 'defer';
  /** The layout options of a fresh layout (an import takes them again). */
  options?: Record<string, unknown>;
  scene?: false;
  expectedRevision?: number;
  expectedLayoutVersion?: number;
}

/** Provisional (#278): the answer of a read that may ask for properties (`query`, `details`, `find`). */
export type DemandReadAnswer<T> = ReadAnswer<T> | DemandAnswer | DemandRefused;

/** Provisional: one graph, its current snapshot, and changes applied in order with revision checks. */
/** Provisional (#827): the import a loaded snapshot was made by, as `load` answers it: the layout options, the view limit where the snapshot knows it (a bounded view or a pending layout) and the node count of the whole graph. */
export interface StoredImport {options: Record<string, unknown>; limit: number | null; nodes: number | null}

export interface Session {
  /**
   * The current snapshot, or null before the first import. With a resident session only its state (`revision`,
   * `layoutVersion`, `collapsedIds`, and while a deferred layout is pending (#294) `layoutPending: true`, `layoutRevision` and
   * `pendingPatches`); `exportSnapshot()` gives the whole snapshot.
   */
  readonly snapshot: SessionSnapshot | null;
  /**
   * Lays out `graph` (nodes with `parentId` are containers) and starts the session on it; changes still under way are
   * dropped. `limit`: the most nodes the first view selects (default: all, at most `MAX_VIEW_LIMIT`). `options`: layout
   * options. A graph over `limit` is kept whole by the session (queries, `neighbourhood`, `find`, `patch` and `diff` see all
   * of it); only the view is bounded, and the answer says what it keeps and leaves out (`kept`, `dropped`, #349,
   * provisional). `layout: 'defer'` (provisional, #350; a resident session only) builds the graph and its structure and
   * leaves the first layout for the first request that needs the drawing (`scene`, `columns`, `export`, a view operation,
   * `layout`); `'now'` lays out whatever the session's `layoutMode`.
   */
  import(graph: Graph, init?: {limit?: number; options?: Record<string, unknown>; layout?: 'defer' | 'now'; graphForm?: GraphForm}): Promise<SessionResult>;
  /** Drops the snapshot; changes still under way resolve as stale. */
  /**
   * Provisional: continues from `snapshot` (made by the host), after the changes queued before; with `reset` (another
   * view) at once, the changes still under way resolving as stale. The engine's `load` request answers the whole scene unless it
   * says `scene: false` (#826): the answer then carries the state only (also for `{op: 'load', bytes: true}`).
   */
  load(snapshot: Snapshot, options?: {reset?: boolean}): Promise<SessionResult>;
  /**
   * Provisional (#305): starts a resident session on a stored whole snapshot (one `exportSnapshot` gave, maybe in an earlier
   * process), without a scene in the answer. Anything queued before is dropped, as for `import`. `content` and `sequence` are those of `content()` of the session it came from (`createSnapshotRecord` keeps them): with them the restored session equals it. Needs a resident session.
   */
  restore(snapshot: Snapshot, init?: {content?: {contentRevision: number; nodes: Record<string, Record<string, unknown>>; edges: Record<string, Record<string, unknown>>; loaded?: unknown}; sequence?: number}): Promise<SessionResult>;
  /** Provisional (#148): keeps the current snapshot under a mark (the same mark while it is unchanged); at most `limit` (default 32). */
  keep(options?: {limit?: number}): Promise<{ok: boolean; mark?: number; error?: string}>;
  /**
   * Provisional (#148): the snapshot kept under `mark` becomes current again with its geometry (next layout version);
   * `evicted` when it is no longer kept, `changed` when the graph changed since.
   */
  recall(mark: number): Promise<SessionResult & {evicted?: boolean; changed?: boolean}>;
  reset(): void;
  /** Whether container `id` is collapsed in the current snapshot. */
  isCollapsed(id: string): boolean;
  /**
   * Collapses or expands container `id`. Provisional (#727): with `carry` the drawing is continued (the local toggle) and the
   * answer says what kept its place (`kept`, `moved`, `added`, `removed`, `declined`); `'required'` refuses where it cannot.
   */
  toggle(id: string, options?: ToggleOptions): Promise<ToggleResult>;
  /**
   * Provisional (#727): collapses or expands many containers in one layout (`'all'`, the containers at a depth counted from 0 at
   * the top level, or a list of ids). The view is that of the same toggles one by one. A container shown in part (`partial`) opens whole in a batch. A set that is in the state asked for already changes nothing and answers ok, also with `carry: 'required'` (nothing changes, nothing to carry). A lane (`as: lanes`) is refused by name.
   */
  toggleContainers(containers: 'all' | {depth: number} | {below: number} | string[], to: 'collapsed' | 'expanded', options?: ToggleOptions): Promise<ToggleResult>;
  /**
   * Provisional (#1153): an edge from the row `rowId` of node `nodeId` (`options.nodeRows`) to the node the row names
   * (`target`). Refused for an unknown row, a row without a target, a target that is not a node and an edge id that exists.
   * The boxes keep their places; `declined` says why the view was laid out whole instead, `moved` what moved.
   */
  liftRow(nodeId: string, rowId: string, edge: LiftedEdge): Promise<ToggleResult>;
  /** Provisional (#1153): takes away the edge `liftRow` drew from the row. */
  dropRow(nodeId: string, rowId: string): Promise<ToggleResult>;
  /** Expands container `id` unless it is open. */
  expand(id: string): Promise<SessionResult>;
  /** Collapses container `id` unless it is collapsed. */
  collapse(id: string): Promise<SessionResult>;
  /** Any other change of the protocol (`direction`, `configure`, `add`, …); snapshot and expected versions are added. */
  apply(request: Omit<EngineRequest, 'snapshot' | 'expectedRevision' | 'expectedLayoutVersion'> & {op: string}): Promise<SessionResult>;
  /**
   * Provisional (path cut-out): the paths between two nodes of the current snapshot, read only. `visible` names the boxes
   * and routes of the current view that carry them; `distance` the hops of every visible node from the path.
   * `edgeKinds`: the paths follow only edges of these kinds (default: every edge).
   *
   * Provisional (#353): `maxSteps` and `overBudget` bound the search (see {@link BudgetInit}; steps are the edge ends of the nodes
   * the search expands); with `overBudget: 'answer'` a cut answer is an empty trace (`found: false`) with `truncated: true`, and
   * `truncated: false` says there is really no path. `signal` cancels the call.
   */
  trace(
    from: string,
    to: string,
    init?: {mode?: 'shortest' | 'all'; edgeKinds?: string[]} & BudgetInit,
  ): Promise<ReadAnswer<TraceAnswer>>;
  /**
   * Provisional (#844): everything on the directed paths between any two of `nodeIds` (at least two different ones; unknown
   * ids and a smaller set are refused by name), up to `hops` edges per path (0 to 1000; default no limit), in one call: the
   * union of `trace` with `mode: 'all'` over all ordered pairs, answered and mapped to the view as `trace`; `found` is false
   * when no path joins two members, `length` is the shortest path between two members. A work budget cut is reported as for
   * `trace` (`truncated`). Also on scope sessions (with `completeness`).
   */
  traceSet(
    nodeIds: string[],
    init?: {hops?: number; edgeKinds?: string[]} & BudgetInit,
  ): Promise<ReadAnswer<TraceAnswer>>;
  /**
   * Provisional: the nodes within `hops` edges (default 1) of a node or of each of a list, read only, answered as
   * `trace` (`nodes`, `edges`, `visible`, `distance`) plus the `hops` of every node; `nodes` can go to `reveal`.
   * `direction`: `out` (what it leads to), `in` (what leads to it) or `both` (default); `edgeKinds`: only these kinds.
   */
  neighbourhood(
    nodeId: string | string[],
    init?: {hops?: number; direction?: 'out' | 'in' | 'both'; edgeKinds?: string[]} & BudgetInit,
  ): Promise<ReadAnswer<NeighbourhoodAnswer>>;
  /**
   * Provisional (read only): what the engine knows about a node or an edge (a drawn line or an edge of the source graph):
   * the containers above a node and the box that shows it, what a collapsed box holds, the edges a line stands for.
   *
   * Provisional (#350): the answer of a node's details carries `layoutPending: true` and no `bounds` while the engine has not
   * made the first layout of a deferred import (`import` with `layout: 'defer'`); the rest is the answer it gives afterwards.
   * Ask again after the layout (`layout()`, `scene()`); a view controller does so itself.
   */
  details(target: DetailTarget, init?: {limit?: number} & BudgetInit & DemandInit): Promise<DemandReadAnswer<DetailsAnswer & {layoutPending?: true}>>;
  /**
   * Provisional (#448, ADR 0043): opens a scope of a partial graph as the session's graph (resident sessions only): the members
   * come from adjacency blocks the host loads. While blocks are missing the answer is `{ok: false, error: 'demand', demand}` and
   * the session is unchanged; repeat with all blocks and `round: demand.round` (or use {@link Session.openScopeWith}).
   * Writes are refused on a scope session; `completeness` says on the reads whether an answer is cut by the scope.
   */
  openScope(scope: ScopeSpec, init?: OpenScopeInit): Promise<ScopeAnswer>;
  /**
   * Provisional (#448): `openScope`, the demand loop run against the host's `loadBlocks(demand)` (blocks as a list or as the
   * answer of `referenceBlocks`), at most `maxRounds` rounds (default 20).
   */
  openScopeWith(scope: ScopeSpec, loadBlocks: LoadBlocks, init?: OpenScopeInit & ScopeLoopInit): Promise<ScopeAnswer>;
  /**
   * Provisional (#448): grows the scope of the session (`expandScope`): by default the frontier by 0 hops, which equals the scope of
   * one more hop. The demand names only nodes that are not members yet; `expanded: false` means nothing new was reachable.
   */
  expandScope(options?: ExpandScopeRequest, init?: ScopeInit): Promise<ScopeAnswer>;
  /** Provisional (#448): `expandScope` with the demand loop run against `loadBlocks`. */
  expandScopeWith(options: ExpandScopeRequest | undefined, loadBlocks: LoadBlocks, init?: ScopeLoopInit): Promise<ScopeAnswer>;
  /**
   * Provisional (#618): takes members back to stubs (`evictScope`), by `keep` or `drop`. Refusals (`pinned`, `budget`, `stale`)
   * change nothing; ids that are no members are listed as `absent`; nothing to evict answers `{changed: false, evicted: []}`.
   */
  evictScope(options: EvictScopeRequest, init?: ScopeInit): Promise<ScopeAnswer>;
  /**
   * Provisional (#585): brings the session to the newer store revision `storeRevision` by diff (`refreshScope`). The declared scope is
   * demanded again at that revision (blocks read at it); the difference to what the session holds is applied as one change, the
   * stubs, boundary and completeness are those of the new scope, the expansions and evictions are forgotten and the change log is
   * cleared (a replica resyncs). The same revision is nothing to do (`refreshed: false`). Every refusal (`stale`, `blockMismatch`,
   * `unknownAnchor`, `budget`, `demandTooLarge`) leaves the session as it was.
   */
  refreshScope(storeRevision: number | string, options?: RefreshScopeRequest, init?: ScopeInit): Promise<ScopeAnswer>;
  /** Provisional (#585): `refreshScope` with the demand loop run against `loadBlocks`. */
  refreshScopeWith(storeRevision: number | string, options: RefreshScopeRequest | undefined, loadBlocks: LoadBlocks, init?: ScopeLoopInit): Promise<ScopeAnswer>;
  /**
   * Provisional (read only): the nodes whose label or id contains `query` (ignoring case), best first, with the box that
   * shows each; at most `limit` (default 20), only `nodeKinds` if given.
   */
  find(query: string, init?: {limit?: number; nodeKinds?: string[]; key?: string} & BudgetInit & DemandInit): Promise<DemandReadAnswer<FindAnswer>>;
  /**
   * Provisional (ADR 0021, M5b; read only): an openCypher query over the session's source graph and its content. Needs an
   * engine built with the cargo feature `query`; otherwise `{ok: false, error}` says so. See {@link QueryAnswer}.
   */
  query(
    text: string,
    init: QueryInit & {demand: {structure: true; maxDemand?: number}},
  ): Promise<DemandReadAnswer<QueryAnswer> | StructureDemandAnswer>;
  query(text: string, init?: QueryInit): Promise<DemandReadAnswer<QueryAnswer>>;
  /**
   * Provisional (ADR 0039, step 1): a write query (`CREATE`, `SET`, `DELETE`/`DETACH DELETE`) as one change. Needs an engine
   * built with the cargo feature `query`. Without `init.apply` nothing changes: apply the answer's `change` later with
   * `change` and `expectedSequence: answer.sequence` (a stale one is refused). See {@link QueryWriteAnswer}.
   */
  queryWrite(text: string, init?: QueryWriteInit): Promise<QueryWriteAnswer>;
  /**
   * Provisional (ADR 0023, R1): sets, unsets or clears properties in the session's content (beside the snapshot, never in
   * it). Needs a resident session.
   */
  payload(change: PayloadChange): Promise<PayloadAnswer | {ok: false; error?: string; stale?: true}>;
  /**
   * Provisional (#497, ADR 0041 step b2): the batch writer (`begin`, `write`, `commit`, `abort`, `properties`). Resident sessions
   * only. A commit is one revision, and journaled as one change; a stale commit is refused (`stale: true`).
   */
  readonly batch: SessionBatch;
  /** Provisional (ADR 0023, R2): structure and content changed as one group; the answer has its `sequence`. */
  change(group: ChangeGroup): Promise<SessionResult & {sequence?: number; contentRevision?: number}>;
  /**
   * Provisional (#277): the patch from a new revision of the source graph (and the complete new properties, resident
   * sessions only) to the session's, compared by id. With `apply` an expressible change is applied as one change; a
   * change the patch cannot carry (ports, buses, constraints) is reported (`expressible: false`) and nothing changes.
   */
  diff(graph: Graph | null | undefined, init?: {payload?: DiffProperties; apply?: boolean; layout?: 'defer' | 'now'; revisionKey?: string}): Promise<DiffAnswer | {ok: false; error?: string; stale?: true}>;
  /**
   * Provisional (#354): the host's key for the content of the source graph (and properties, if the host keys them together).
   * With `key` the engine records it for the source graph as it is; the answer is the key held now (`null` when none, or the
   * source graph changed since). `diff(undefined, {revisionKey})` is then answered from the session when the key matches, and
   * refused (error text "Unknown revisionKey: …") otherwise. A resident session only.
   */
  revisionKey(key?: string): Promise<{ok: true; revisionKey: string | null} | {ok: false; error?: string}>;
  /**
   * Provisional (#592, ADR 0045 I2, read only): a page of the source graph's rows, nodes then edges in id (byte) order, each with
   * its content hash (`hashVersion` 1: the first 128 bits of SHA-256 over a canonical encoding, 32 hex digits) and the row a store
   * writes (the entity's fields and its `properties`). `limit` is 1 to 10000 (default 1000); `cursor` is the `next` of the page
   * before; a cursor of another revision is refused ("Stale cursor"). `expectedRevision` and `expectedContentRevision` refuse a
   * stale session. A resident session only; refused on a scope session, a bounded import and on-demand content.
   */
  exportRows(init?: RowPageRequest): Promise<RowPage<RowExport> | {ok: false; error?: string}>;
  /**
   * Provisional (#592): the rows that differ from `base`, the `{kind, id, hash}` rows the host's store holds (`null`: none, so every
   * row is an add). Rows at or before the cursor are ignored in `base`, so only the rest of it need be sent. An add and a change
   * carry the new `row`; a change also `from`, the hash the base held; a remove carries the base's hash.
   */
  diffRows(init: RowPageRequest & {base: {rows: RowKey[]; hashVersion: 1} | {hold: string} | null; head?: {hold: string}}): Promise<RowPage<RowDiff> | {ok: false; error?: string}>;
  /**
   * Provisional (ADR 0057, D1): keeps the revision the session stands at. A read names it (`exportRows({hold})`, `diffRows({base:
   * {hold}})`) and answers as the same read taken at that revision, whatever writes follow. Refused `overBudget` when the budget
   * (`holdBudget`; the default holds none) has no room. A session that was restarted or recovered answers the key `gone`. The clock is
   * this host's (`nowMs`): a hold expires after a minute without a read that names it.
   */
  hold(init?: {nowMs?: number}): Promise<HoldAnswer>;
  /** Provisional (ADR 0057, D1): ends a hold. A hold that is gone answers `{ok: false, error: 'gone', reason}`. */
  releaseHold(hold: string): Promise<{ok: true; released: true} | HoldGone>;
  /** Provisional (ADR 0057, D1): the most revisions (and bytes) this session may hold; the default holds none. */
  holdBudget(budget: {count: number; bytes?: number}): Promise<{ok: true; count: number; bytes: number | null} | {ok: false; error?: string}>;
  /**
   * Provisional (#588, ADR 0045 S2): the `rows` of `diffRows` (all pages, in order) as the body of a `change` that takes this session,
   * which holds the base the rows were made against, to the head: new rows are added, changed ones changed in place, removed ones
   * removed, and the properties set, and unset where the new row lacks a key the session has. Read only; one diff is one change.
   * Refused: a row that is not a diff row, an id twice, a changed node with `apex` or `points`.
   * Provisional (ADR 0057, D5): `membership` rows are written as the replaced groups of `memberships`; a group or dimension the session does not declare, and any `unresolvedEdge` row, answer `{ok: false, expressible: false}`.
   */
  rowsToChange(init: {rows: RowDiff[]}): Promise<{ok: true; hashVersion: 1; revision: number; contentRevision: number; change: RowsChange} | {ok: false; error?: string; expressible?: false}>;
  /**
   * Provisional (#838, ADR 0045 I10, read only): finds the entities that carry `text` as their id, name or qualified name in the
   * session's own lookup index (made by `build.seal({index})` or read from the record the session was loaded from) and in the ones
   * `openIndex` opened, in the order of the sources and then of the ids (as bytes). The match is exact: the text must equal the key
   * byte for byte (no case folding, trimming or separator rules; the qualified name is the host's). `count` is the number of entities
   * found, whatever `limit` (default 100) cuts from `matches`; `ambiguity` is the same number (0: none, 1: unique, more: ambiguous) and
   * `perSource` splits it. A session's own index that describes an earlier state (the source was written since) is not asked and is
   * named in `stale`. A resident session only.
   */
  lookup(init: {text: string; by?: Array<'id' | 'name' | 'qualifiedName'>; limit?: number}): Promise<LookupAnswer | {ok: false; error?: string}>;
  /**
   * Provisional (#845, ADR 0058, first slice; read only): the keyed join of this session's references against the other sources. Each
   * node of `kinds` (default all) carries references as text in `reference`: `'label'`, or `'payload:<key>'` (a text, or a list of
   * texts, each once; other values are no reference). Each is resolved exactly as `lookup` does (`by`, default all three fields) in
   * the indexes `openIndex` opened; the session's own index is left out unless `crossSessionOnly: false` (default true). The answer
   * is the derived edges `from` the referencing node `to` a node of another source (logical direction kept), each with the
   * `ambiguity` (the number of nodes the reference resolved to; all of them are edges), the `unresolved` references, and the keys
   * with more than `maxCandidatesPerKey` (default 16, at most 1000) nodes: no edge is made for them, they are counted in
   * `droppedKeys` (distinct texts) and `droppedPairs`. The order is the nodes' ids, a node's references in the order of its value,
   * the candidates by source name and id (bytes): the order the indexes were opened in does not show. Nothing is written: no
   * session's graph gets an edge. A join that would pass `maxRows` (default 10 000, at most 1 000 000; edges and unresolved
   * references) is refused `overBudget` naming the limit and the node it stopped at; one that would pass the session's byte cap
   * (`sessionLimit`) is refused `tooLarge`. Nothing partial is answered. Refused too: no index to ask, a compact session, a scope.
   * Every answer names the indexes it read (`indexes`, with a content key each) and the session's state (`asOf`); a request may pass
   * `expectedIndexes` (the keys of an earlier answer) and is refused `stale` naming the source when one differs, is gone or is new.
   * Not yet (ADR 0058 steps 3 and on): other key forms (`idSuffix`, case folding), a join between two sessions of a store with
   * revisions and a cursor, a layer. A resident session only.
   */
  join(init: JoinRequest): Promise<JoinAnswer | {ok: false; error: 'overBudget'; limit: 'maxRows'; maxRows: number; at: string} | {ok: false; error: 'overBudget'; limit: 'maxWork'; maxWork: number; at: string} | {ok: false; error: 'tooLarge'; bytes: number; cap: number; held: number} | {ok: false; error: 'stale'; sources: Array<{source: string; expected: string | null; current: string | null}>} | {ok: false; error?: string}>;
  /**
   * Provisional (#838): opens the lookup index of a file under `source`: an index file (`exportIndex`) or a snapshot record
   * (`exportBinary` of a session sealed with an index; only its index is read, not the graph). The session needs no graph, so a pass
   * over several sources holds nothing but their indexes. The same name again replaces the index. Refused: `noIndex` (a record
   * without one), `badBinary`, `unsupportedFormat`, `tooLarge` (`maxFileBytes`). Needs an engine with a framed call; a host without one (the HTTP backend, `layout-command`) sends the raw operation `{op: 'openIndex', source, data}` with the file as base64 text, under the same limits (#845). The opened
   * indexes are not part of what a recovery rebuilds (open them again).
   */
  openIndex(file: Uint8Array, init: {source: string; maxFileBytes?: number; verifyCrc?: boolean}): Promise<{ok: true; source: string; entries: number; sources: string[]} | {ok: false; error?: string; reason?: string}>;
  /** Provisional (#838): drops an index `openIndex` opened (not the session's own). */
  closeIndex(source: string): Promise<{ok: true; source: string; sources: string[]} | {ok: false; error?: string}>;
  /**
   * Provisional (#838): the session's own lookup index as a file of its own (`ARQB` kind 3), the same bytes on every platform; `{ok:
   * false}` when the session has none of its current state. Needs an engine with a framed call.
   */
  exportIndex(): Promise<{ok: true; file: Uint8Array; source: string; entries: number} | {ok: false; error?: string}>;
  /**
   * Provisional (#588, ADR 0045 I1 and I3): the build buffer of a resident session, a bulk load in batches that ends in the first
   * revision, as `import` of the same graph (nodes and edges in id order) makes it. While it is open, every other request is refused,
   * reads included. A session sealed this way cannot be recovered (the batches are not kept).
   */
  build: {
    /**
     * Opens the buffer; `budget.bytes` is its cap in the portable model of the byte cap (#590); without it the buffer is bounded only by
     * the session's own cap, at `seal`. The answer's `build.buildId` is carried by every later request of this build by the session
     * (`buildId` in an argument overrides it); a request of an earlier build is refused (`Stale build id`).
     */
    begin(init?: {budget?: {bytes: number}}): Promise<BuildAnswer>;
    /**
     * One batch, all of it or nothing. `seq` counts the batches from 0 without gaps: a repeated number with the same counts is
     * taken once (`build.duplicate`), a later one is refused (`sequenceGap`), a batch over the budget too (`tooLarge`, `scope: 'build'`).
     * Edge ends and parents may arrive in a later batch; an edge with no target is left out at the seal, as `import` does.
     */
    append(batch: BuildBatch & BuildSignal): Promise<BuildAnswer | BuildRefusal>;
    /**
     * Provisional (#838, ADR 0045 I12): the counters of the open build (`next`, `nodes`, `edges`, `bytes`, `cap`), the same as an `append`
     * answers; the same request gives the same answer. No callback crosses the boundary: a host that wants a live figure asks.
     */
    status(): Promise<BuildAnswer>;
    /**
     * Provisional (#838, ADR 0045 I5, S4): the cap on all open builds of the engine process together, in the portable model:
     * `processBytes` a whole number sets it, `null` removes it, none reads it; `held` is what the open builds hold now. An `append` that
     * would take the sum over it is refused `tooLarge` with `scope: 'process'`, `cap`, `held` and `wanted`, the build unchanged; a build
     * gives its bytes back at `seal`, `abort` or when its session closes. The cap is a property of the process, not of the session: any session of the process can set it (the process belongs to one host), and a restart of the process (the backend restarts on a message timeout) drops it, so the host sends `limit` again.
     */
    limit(init?: {processBytes?: number | null}): Promise<{ok: true; build: {processBytes: number | null; held: number}} | {ok: false; error?: string}>;
    /**
     * Provisional (#838, ADR 0045 I7, ADR 0046): the open buffer as a checkpoint file (`file`, an `ARQB` file of kind 4: the entities sorted
     * by id, the ports, the payload and the host's `meta`, up to 4096 bytes of text). The same content gives the same bytes whatever the order
     * and the size of the batches were. The build stays open and unchanged; while it runs the engine holds, beside the file, a pointer per entity, a copy of the ports, the payload as JSON text and the string table (not counted against the budget or the process cap); a node with `apex` or `points` is refused by name (no columns yet).
     * Needs an engine with a framed call (WASM, native): over the backend's HTTP it is refused. A cancelled call answers `cancelled`.
     */
    checkpoint(init?: {meta?: string}): Promise<BuildAnswer & {file: Uint8Array; size: number} | BuildRefusal>;
    /**
     * Provisional (#838, ADR 0045 I7): opens a build that holds what a checkpoint file held (in a session with no build open, also in
     * another process); `append` goes on from it, with `seq` numbered from 0 again (the file keeps no batch table: the host's position is in
     * `meta`, which the answer returns as `build.meta`). `budget` and the process cap apply to what the file claims (checked from its header before anything is decoded) and holds (`tooLarge`); `meta` is at most 4096 bytes on both sides. A damaged or
     * foreign file is refused by name (`badBinary`, `unsupportedFormat`) and opens nothing. A resumed build that gets the batches the straight
     * build got after the checkpoint seals to the same session as the straight build.
     */
    resume(file: Uint8Array, init?: {budget?: {bytes: number}; maxFileBytes?: number; verifyCrc?: boolean}): Promise<BuildAnswer & {build: {resumed: true; meta?: string}} | BuildRefusal>;
    /**
     * Provisional (#913): `append` of a batch as the columns of the column contract (`ColumnBatch`, docs/integration-guide.md): a
     * full reload is `begin`, a few of these, `seal`, one pass over the rows. With a framed call (WASM, native) the columns travel as one
     * binary frame (`encodeColumnBatch`), with none (the backend over HTTP) as JSON; the answer and the sealed session are the same.
     * Refused by name: a column of the wrong length (`Column length mismatch`), a damaged frame (`badBinary`). A duplicate id across
     * batches is refused at the seal, as `import` refuses it.
     */
    appendColumns(batch: Omit<BuildBatch, 'nodes' | 'edges' | 'columns'> & {columns: ColumnBatch} & BuildSignal): Promise<BuildAnswer | BuildRefusal>;
    /** Checks the whole graph, makes the first revision and closes the buffer; a seal that is refused (for its request or for the graph) leaves the buffer open and the session as it was; only `abort` clears it. */
    seal(init: {limit: number; options?: Record<string, unknown>; layout?: 'defer' | 'now'; scene?: boolean; /** Provisional (#838): makes the lookup index of the sealed graph and content (`true`: the name is the label). */ index?: true | LookupIndexSpec}): Promise<SessionResult & {build?: {sealed: true; batches: number; nodes: number; edges: number; bytes: number; /** The index made, or why it could not be (the seal itself has succeeded). */ index?: {source: string; entries: number; bytes: number} | {built: false; reason: string}}}>;
    abort(): Promise<{ok: true; build: {aborted: true; batches: number; nodes: number; edges: number}} | {ok: false; error?: string}>;
  };
  /** Provisional (ADR 0023, R2): the change groups after `sequence`, or `resync` when the log no longer has them. */
  changesSince(sequence: number): Promise<{ok: true; sequence: number; changes?: Array<ChangeGroup & {sequence: number}>; resync?: true} | {ok: false; error?: string}>;
  /**
   * Provisional (#886): what changed since the revision `sequence`, as marks: the nodes and edges added, changed and removed, by
   * id, sorted bytewise, netted over the writes (added then removed is nothing). A removed item is listed by id only (its last
   * geometry is in the scene the host drew before, `sceneDiff` names it the same way). A revision the log no longer holds, or
   * does not have, is refused with its number (`revision`), never answered from a newer one.
   */
  changesSince(sequence: number, options: {marks: true}): Promise<{ok: true; sequence: number; since: number; marks: ChangeMarks} | {ok: false; revision?: number; error?: string}>;
  /**
   * Provisional (ADR 0023, R7): moves a resident session to another engine (a new worker) so that the old one can be
   * ended and its memory comes back; the view, the content and the change log's number move with it.
   */
  recycle(newEngine: Run): Promise<{ok: true; unchanged: true; sequence: number; contentRevision: number} | {ok: false; error?: string; stale?: true}>;
  /** Provisional (ADR 0023, R7): what the session holds, part by part (estimated), and from WASM the module's heap. */
  memory(init?: {recommendations?: boolean}): Promise<SessionMemory | {ok: false; error?: string}>;
  /**
   * Provisional (ADR 0054, S1): folds the chunked source (the graph of an unbounded session after deferred writes): the writes since
   * the last fold become the base and the result is published as the next revision with an empty delta. The tombstones stay and
   * every position stays, so no chunk is rebuilt (O(chunks)). With `compact: true` the tombstones are removed too (the entries behind
   * the first one move down and are rebuilt: O(entries behind it), whatever the delta). Neither changes an answer (the content and
   * the digest stay; the revision number advances). The engine never folds or compacts on its own: a write's answer carries
   * `foldRecommended: true` once the writes since the last fold touched more than a share of the live elements, and
   * `compactRecommended: true` once the tombstones passed a share of the positions, and `memory` answers `fold`, but only for a
   * request with `recommendations: true` (without it every answer is what a flat source gives). A fold changes the revision: an
   * `exportRows` or `diffRows` cursor made before it is refused (`Stale cursor: it was made at state ...`); start the walk again.
   * `fold` keeps the query store and the weights; a compaction drops them (the positions move) and, under a `maxBytes` cap, is
   * refused with `tooLarge` when the new source beside the old one would not fit.
   * `folded: false` with a `reason` (`notChunked`, `emptyDelta`) publishes nothing. `expectedRevision` is checked as a patch checks
   * it. Needs a resident session.
   */
  fold(init?: {compact?: boolean; expectedRevision?: number}): Promise<SessionResult & {folded?: boolean; reason?: 'notChunked' | 'emptyDelta'; fold?: FoldStats}>;
  /**
   * Provisional (ADR 0024, C3, read only): the heap `request` will need at its peak, estimated before it runs, on the
   * current view; `request` as the session would send it (`{op: 'toggle', nodeId}`). Changes nothing. An operation it
   * does not know is refused with `heavy: true` (it lays out or refines: run it alone) or `heavy: false` (a read).
   */
  estimate(request: {op: string; [field: string]: unknown}): Promise<MemoryEstimate | {ok: false; error?: string; heavy?: boolean}>;
  /**
   * Provisional (#912, read only): the memory of importing a graph, from its counts, before there is a graph (nothing is
   * imported or changed). Refused (`ok: false`) for counts it cannot read.
   */
  estimateCounts(counts: EstimateCounts): Promise<ImportCountsEstimate | {ok: false; error?: string}>;
  /** Provisional (ADR 0023, R7): gives parts back; the snapshot stays. */
  release(parts: Array<'content' | 'changeLog' | 'columns' | 'overview'>, init?: {keys?: string[]}): Promise<(SessionMemory & {released: number}) | {ok: false; error?: string; stale?: true}>;
  /** Provisional: without options, the whole content for a resync. With nodeIds, only those nodes (no edges or loaded marks); keys omitted loads all their properties, keys set reads just those cells. In demand mode, missing cells/rows answer with a demand. */
  content(options?: DemandInit & {nodeIds: string[]; keys?: string[]}): Promise<{ok: true; contentRevision: number; sequence: number; nodes: Record<string, Record<string, unknown>>; edges: Record<string, Record<string, unknown>>} | {ok: false; error?: string; demand?: Demand}>;
  /** Provisional (read only): a look into a collapsed container without opening it. */
  peek(nodeId: string, init?: {limit?: number}): Promise<ReadAnswer<PeekAnswer>>;
  /**
   * Provisional: changes the graph without a new import (removals first; a removed node takes what it holds and its
   * edges along); the view keeps its state and is laid out as a toggle lays it out (abstracting views and views with
   * buses) or again from where it was.
   */
  patch(patch: GraphPatch, init?: {layout?: 'defer' | 'now'; recommendations?: boolean}): Promise<SessionResult>;
  /**
   * Provisional (#294): makes the layout that deferred changes left pending, once for all of them; the next layout version
   * and the scene. With `compute: false` only the state (`layoutPending`). Needs a resident session.
   */
  layout(init?: {compute?: boolean}): Promise<SessionResult & {layoutPending?: boolean; laidOut?: true; coalescedPatches?: number}>;
  /**
   * Provisional (#344, item 7): builds the property indexes of the given node keys ahead of the first query, in the order given
   * (`[]` clears the setting). Answers, step counts and errors of queries are byte-identical with and without it. A refused
   * request (unknown key, mixed column, content loaded on demand, bad entry) changes nothing. Needs a resident session.
   */
  index(keys: Array<string | {on?: 'nodes'; key: string}>): Promise<{ok: true; keys: string[]; built: string[]} | {ok: false; error?: string}>;
  /** Without `keys`: reports the configured keys and those whose index is kept now (`kept`); nothing is built. */
  index(): Promise<{ok: true; keys: string[]; kept: string[]} | {ok: false; error?: string}>;
  /** Provisional (#294): `'onDemand'`: patches defer their layout unless they say `layout: 'now'`; `'immediate'` is the default. */
  layoutMode(mode: 'onDemand' | 'immediate'): Promise<{ok: true; layoutMode: 'onDemand' | 'immediate'; layoutPending: boolean} | {ok: false; error?: string}>;
  /**
   * Provisional (drag API): pins `nodeId` at `position` (in its parent's frame, as `toReactFlow` gives `position`), or
   * where it is now. The layout keeps a pinned node in place.
   */
  pin(nodeId: string, position?: {x: number; y: number}): Promise<SessionResult>;
  /** Provisional (drag API): releases the pin of `nodeId`; the layout may move it again. */
  unpin(nodeId: string): Promise<SessionResult>;
  /**
   * Provisional (drag API): starts moving leaf `nodeId` to `position` (in its parent's frame). `others` maps further
   * nodes moved with it (a selection) to their positions; the set is fixed for the gesture. Each applied step changes the
   * session's snapshot (`onChange`); other changes wait until the gesture ends.
   */
  drag(nodeId: string, position: {x: number; y: number}, init?: {others?: Record<string, {x: number; y: number}>}): DragHandle;
  /** Provisional: opens the groups that hold `nodeIds`; with `partial` (default true) only as far as needed. */
  reveal(nodeIds: string[], init?: {partial?: boolean}): Promise<SessionResult>;
  /** Provisional: hides nodes by kind or id (with what they hold) and edges by kind, keeping the place of the rest, or
   * (`compact: true`) laying the view out again without them; `hide` replaces what was hidden before, `{}` shows everything.
   * `dropOrphans: true` (#709) also hides the nodes that lost their last visible edge through the hide. */
  filter(hide?: Hidden): Promise<SessionResult>;
  /** The scene of the current snapshot, computed once per snapshot. Throws the engine's error. */
  /**
   * With `fields` (provisional, ADR 0049 section 3; see {@link ScopeInit.fields}): the scene with `fields: {values, missing}` on the nodes
   * and routes of the named kinds, asked afresh every time (it is not cached, as it depends on what the host has loaded). What is
   * `missing` is loaded with `payload`, and the scene asked again; this client does not do it.
   */
  scene(init?: {fields?: SceneFieldsRequest}): Promise<Scene>;
  /**
   * Provisional (ADR 0049 section 3): the scene with `fields` and the engine's demand for the keys it marks `missing`, from the same
   * `ok` answer: `{scene, demand?, demandSize?}`. The host loads `demand` with `payload` and asks again with `round: demand.round`.
   * Asked afresh every time; `scene()` is unchanged. Throws the engine's error.
   */
  sceneWithDemand(init?: {fields?: SceneFieldsRequest; round?: number}): Promise<{scene: Scene; demand?: Demand; demandSize?: number; maxDemand?: number}>;
  /**
   * Provisional (ADR 0019, step 4): the scene of the current snapshot as columns. In a resident WASM session called
   * directly, the arrays are views into the engine's memory, valid until the next request to the session (copy what
   * you keep); through a worker they are copies transferred once; otherwise they are built from the scene.
   */
  columns(): Promise<SceneColumns>;
  /**
   * The whole snapshot: the current one, or with `resident` the one the engine keeps (for saving or hand-over). A resident
   * session always asks the engine (also when the import answered only the state); `null` only when the session has no
   * graph yet (nothing imported or loaded). Throws the engine's error otherwise. `load` takes the result back.
   */
  exportSnapshot(): Promise<Snapshot | null>;
  /**
   * Provisional (#827): the snapshot as a binary file (ADR 0046) with the session's content and change log's number: `file` is a
   * `Uint8Array`. `layout: 'pending'` leaves a pending first layout pending (no drawing in the file; `layoutPending: true`, and `digest`
   * of the source graph): the session that loads it lays out on first use. Another pending layout is made first (`laidOut: true`).
   * `content: false` leaves the content out. Provisional (#1133): with `chunkBytes` the file comes as `chunks` (an async iterable of
   * `Uint8Array`s of at most that many bytes, read once) with its `size`, not as `file`: the engine writes one section at a time and the
   * file is never held whole; `close()` ends a stream that is not read to its end (no recovery: a lost session answers as it is). A resident session on an engine with a framed call (`runFramed` of a WASM session, `framed` of a native one) only.
   */
  exportBinary(init?: {layout?: 'pending'; content?: boolean; lenses?: Record<string, LensDefinition>; overviews?: Record<string, OverviewPlaces>; chunkBytes?: number}): Promise<{ok: boolean; error?: string; file?: Uint8Array; chunks?: AsyncIterable<Uint8Array>; size?: number; close?(): void; layoutPending?: true; digest?: string; laidOut?: true}>;
  /**
   * Provisional (#827): starts a resident session on a binary snapshot file (what `exportBinary` gave), as `restore` does for the JSON
   * snapshot; the file's content and change log's number come with it. A file with its layout pending answers `layoutPending` and the
   * source graph's `digest`. With `recovery` the file is kept in memory as the base of a recovery until a checkpoint replaces it.
   * Provisional (#1133): `file` may be an iterable of chunks (what `exportBinary({chunkBytes})` gave), fed to the engine as they come; a
   * stream that is cut or wrong is refused with the engine's message (`badBinary`, `unsupportedFormat`, `engineMismatch`, `tooLarge`) and
   * the session is not loaded half. With `recovery` the chunks are gathered into one buffer first.
   */
  restoreBinary(file: Uint8Array | AsyncIterable<Uint8Array> | Iterable<Uint8Array>, init?: {sequence?: number}): Promise<SessionResult & {digest?: string; stored?: StoredImport}>;
  /** Whether the snapshot stays in the engine. */
  readonly resident: boolean;
  /**
   * Provisional (#250): takes the recovery checkpoint now, after the changes queued before it: `{ok, lean, ms}`, or `{ok:
   * true, skipped: 'layoutPending'}` while a deferred layout is pending. Needs the `recovery` option.
   */
  checkpoint(): Promise<EngineResponse>;
  /** Provisional (#250): resolves when the changes queued so far, and the recovery checkpoints taken after them, are done. */
  settled(): Promise<void>;
  /** Provisional (#250): finds out whether the engine still has the session, recovering it if not. `{ok, recovered}`, or the failed answer (`evicted`, `recoveryFailed`). Cost (#824): one `changesSince` request that the engine answers from the change log's counter, O(1) whether or not something was written; it does not flatten the source or scan the log. */
  ping(): Promise<EngineResponse>;
  /** Provisional (#250): what recovery keeps and has done. */
  readonly recovery: SessionRecoveryState;
  /** Ends a resident session in the engine (frees its snapshot); the session is not usable afterwards. */
  close(): Promise<void>;
}

/** A session whose snapshot stays in the engine (`openSession`); requests leave the snapshot out. Provisional. */
export interface ResidentSession {
  run(request: EngineRequest): EngineResponse | Promise<EngineResponse>;
  close(): unknown;
  /** Provisional (ADR 0019, step 4): the scene as columns, where the engine keeps them (WASM, a worker). */
  columns?(): SceneColumns | Promise<SceneColumns>;
  /** Provisional (step 4): an `overview` request answered with typed arrays for the numbers, where the engine can. */
  overview?(request: EngineRequest, init?: {copy?: boolean}): EngineResponse | Promise<EngineResponse>;
}

/** Provisional (ADR 0041, decision 5, addendum): what `openSession` takes; see `createSession`'s `writes`. */
export interface OpenSessionOptions {
  writes?: 'copy' | 'inPlace';
  /** Provisional (#590): a byte cap for the session (see `createSession`'s `maxBytes`). */
  maxBytes?: number;
}

/** Creates a session on an engine `run`, synchronous (`loadEngine`) or asynchronous (`workerRun`). */
export function createSession(
  run: (Run | ((request: EngineRequest) => Promise<EngineResponse>)) & {
    openSession?: (options?: OpenSessionOptions) => ResidentSession | Promise<ResidentSession>;
  },
  init?: {
    onChange?: (snapshot: Snapshot) => void;
    /**
     * Provisional (ADR 0041, decision 5, addendum), resident sessions on the native engine (`@arqlet/node`): `'copy'` (default) a
     * write builds beside the published revision, so readers never wait; `'inPlace'` a write takes the revision out and edits it in
     * place when nobody else holds it (the cost of 0.14.1), and a read that arrives during the write waits until it publishes. Only
     * for a session that nobody reads while it is written. When a reader holds the revision the write copies, so the answers are the
     * same either way. The native engine's choice for this session alone; the WASM engine, a worker and the backend ignore it, and so does the second factory, `run.openSession()` taking no options (`createOverviewSession`, and the `openSession(): Promise<ResidentSession>` of `workerRun` and `httpRun`).
     */
    writes?: 'copy' | 'inPlace';
    /**
     * Provisional (#590): an opt-in byte cap for a resident session, a whole number of at least 1, in the engine's portable model
     * (the same figure on native and WASM; not the heap). A growing request (`import`, `load`, `patch`, `change`, `diff`,
     * `payload`, `queryWrite`, `expandScope`, a batch's `write` and `commit`) that would take the session over it answers
     * `{ok: false, error: 'tooLarge', bytes, cap, held}` and changes nothing (the revision, the content, the log and the open batch
     * stay); the open batch counts. Sent as the request `sessionLimit` after the session is opened (and again after a recovery or
     * a recycle), so every engine and the backend take it. A session that is not resident has no cap.
     */
    maxBytes?: number;
    /**
     * Provisional (ADR 0019): keep the snapshot in the engine. Requests carry only the change and answers bring the
     * scene; `snapshot` is then the session's state (revision, layout version, collapsed containers). `'auto'` (default):
     * where the engine can (`openSession`); `true`: always; `false`: never.
     */
    resident?: boolean | 'auto';
    /** Provisional (#344, item 7): as `session.index(keys)`, applied before the first request of a resident session and kept by recovery. */
    index?: Array<string | {on?: 'nodes'; key: string}>;
    /**
     * Provisional (#250, ADR 0023 S2): recover a resident session the engine no longer has (evicted for a byte limit, lost in a
     * restart; every engine answers `{ok: false, error: 'Unknown session'}`): it is reopened from what this side kept, and the
     * request is repeated once. Off by default. `true` takes the defaults.
     */
    recovery?: boolean | SessionRecoveryOptions;
  },
): Session;

/** Provisional (#250): what a session keeps to recover, and when it takes a new checkpoint. */
export interface SessionRecoveryOptions {
  /**
   * When the checkpoint (the engine's state as a lean snapshot, with the content and the change log's number) is renewed:
   * `'auto'` (default) when replaying the journal (and the import, before the first checkpoint) would take more than
   * `checkpoint cost / overhead`, so that staying recoverable costs about `overhead` of the time the changes take; `'journal'` when
   * the journal holds `maxJournal` requests or `maxJournalBytes`; `'change'` after every change (the least to replay, one export per
   * change); `'manual'` only by `session.checkpoint()`. All of them also when the journal reaches `maxJournal` or `maxJournalBytes`,
   * and never while a deferred layout is pending (an export would make it).
   */
  checkpoint?: 'auto' | 'journal' | 'change' | 'manual';
  // Limits (provisional): snapshots kept by `keep` before a checkpoint are not carried (a `recall` of such a mark answers
  // `evicted`; marks are never reused). The state of an overview made with the `overview` operation is not in a checkpoint:
  // after a recovery from one, an overview continuing from it is refused until a new one is laid out.
  /** With `'auto'`: the share of the changes' own time a checkpoint may cost (default 0.25). */
  overhead?: number;
  /** Requests in the journal that make a checkpoint due (default 64). */
  maxJournal?: number;
  /** Estimated size of the journal that makes a checkpoint due (default 8 MiB). While a layout stays pending the journal is dropped at eight times this and the session cannot be recovered until a checkpoint is possible. */
  maxJournalBytes?: number;
  /**
   * Keep the graph given to `import` (a reference, no copy) to give back to the engine. Default: true, and false where `source`
   * is given (the host holds the graph; a whole graph per session is not kept here). With `false` and a `source`, a checkpoint is lean.
   */
  keepSource?: boolean;
  /**
   * Gives the source graph when none is kept: `{reason: 'import'}` for the import the session started from, `{reason:
   * 'checkpoint', digest}` for a lean checkpoint. The engine checks the graph against the checkpoint's digest and refuses another.
   */
  source?: (need: {reason: 'import' | 'checkpoint'; digest?: string}) => Graph | null | undefined | Promise<Graph | null | undefined>;
  /** Called after each recovery with what it did. */
  onRecover?: (recovered: {kind: 'import' | 'checkpoint'; replayed: number; ms: number}) => void;
}

/** Provisional (#250): what recovery keeps and has done. */
export interface SessionRecoveryState {
  enabled: boolean;
  base: 'import' | 'checkpoint' | null;
  /** Requests applied since the base, replayed in a recovery. */
  journal: number;
  journalBytes: number;
  /** Milliseconds a recovery would take to replay (the import, before a checkpoint, and the journal), as the requests took the first time. */
  replayMs: number;
  checkpoints: number;
  recoveries: number;
  last: {kind: 'import' | 'checkpoint'; replayed: number; ms: number} | null;
  lastCheckpoint: {ok: true; lean: boolean; ms: number} | null;
  /** Why recovery cannot be done (set after a failed recovery or an outgrown journal); requests are then answered with `recoveryFailed`. */
  failed: string | null;
  /**
   * Why a recovery now would not give the same session, until the next checkpoint (a `refine` with `budgetMs`, a wall-clock
   * budget, stops where the machine's speed says; use `workBudget`). A recovery is then refused. A checkpoint follows by itself
   * unless the policy is `'manual'`.
   */
  unreplayable: string | null;
}

/** Provisional: what `createViewController({refine})` runs refinements with. */
export type RefineRun = (
  request: EngineRequest,
  init?: {onPublication?: (publication: {jobId: string; sequence: number; snapshot: Snapshot}) => void; signal?: AbortSignal},
) => Promise<EngineResponse>;

/** Provisional: a refinement engine on its own worker, with each progressive request's intermediate results. */
export function workerRefineRun(worker: Worker): RefineRun;

/**
 * Wraps a worker of `createEngineWorker` as an asynchronous run. `onPublication` receives the progressive publications
 * of a running request.
 *
 * One `workerRun` serves any number of sessions, sources and overview sessions on its worker (#881). The worker runs the
 * messages one after the other in the order they were sent, so the requests of all of them queue in that order; each answer
 * goes to the call that made the request, and no session sees another's. A worker takes one wrapper only: a second
 * `workerRun` (or `workerRefineRun`) on a worker that has one throws, because two wrappers number their requests apart and
 * would take each other's answers. Share the returned run. It ignores the `WorkerReady` message.
 */
export function workerRun(
  worker: Worker,
  init?: {onPublication?: (requestId: number, message: unknown) => void},
): ((request: EngineRequest) => Promise<EngineResponse>) & {
  openSession(): Promise<ResidentSession>;
  /** Provisional (ADR 0033 step 2, #366): a source and its views kept in the worker. */
  openSource(graph: unknown, options?: import('./wasm-client.js').OpenSourceOptions): Promise<import('./wasm-client.js').EngineSource<'async'>>;
};

/**
 * Provisional: a backend as an asynchronous run (`${base}/op`), with sessions kept in the backend
 * (`${base}/session`). `fetchImpl` replaces `fetch`.
 */
export function httpRun(
  base?: string,
  init?: {fetchImpl?: typeof fetch},
): ((request: EngineRequest) => Promise<EngineResponse>) & {openSession(): Promise<ResidentSession>};

/**
 * An overview request without `op` and `graph` (`OverviewRequest` in `@arqlet/contracts`): `start` without positions
 * continues from the last overview, `start.nodes` (places by node id) from the places given, also on a new graph, and
 * keeps their clusters. Provisional (#241): a new graph (`open`) with `start: {}` continues from the session's own last
 * places by id; `start: {x, y, r}` by index after a continuation by id belongs to the clusters of that answer (the
 * session converts it to places by id where it keeps no engine session, and refuses arrays of another length). A typed-array
 * `start.x` after such a continuation works in a non-resident session and with `columns`; a resident session without `columns`
 * fails on it, because JSON turns typed arrays into objects (send plain arrays there). With
 * `edgeIds: true` the answer names its edges (`edgeIds`, aligned with `edges`; ask each time).
 */
export type OverviewSessionRequest = Omit<OverviewRequest, 'graph'>;

/** The answer to an overview request: `overview` (ids, parent, x, y, r, labels, kinds, …) when `ok`. */
export interface OverviewAnswer {
  ok: boolean;
  overview?: Overview;
  error?: string;
  /** A new `open` overtook it; nothing was applied. */
  stale?: boolean;
}

/** Provisional: an overview of one graph, laid out again as the host asks; the graph stays in the engine where it can. */
export interface OverviewSession {
  /** Lays out `graph`; replaces the graph the session had. */
  open(graph: Graph, request?: OverviewSessionRequest): Promise<OverviewAnswer>;
  /** Lays out the graph again; `start` without positions continues from the last overview (same cluster options).
   * With `edgeData: true` the answer has each edge's kind and weight, with `edgeIds: true` each edge's id (ask each time). With `containerStats: true` it has
   * each container's inner-edge share and modularity term and the modularity per depth (`containerStats`, ask each
   * time). Provisional: `workBudget` bounds
   * the work deterministically and the answer reports it (`work`); `overBudget: 'refuse'` refuses instead of packing
   * what did not fit, and the session keeps its last overview (ask each time). Provisional (#235): `start: {fill: [id]}`
   * arranges those containers anew inside their discs and keeps every other place (`fill` in the answer, ask each
   * time). Provisional (#239): `start: {carry: true}` continues by id from the last overview, also after `groups` (or
   * the graph, with `open`) changed: nodes whose container changed start from their earlier places, and the answer
   * says how far the nodes moved (`movement`, ask each time). Provisional (#355): `options.groups` steps may be
   * `{id, label?}` (a group with an id of its own), `options.compressGroups: true` shows a chain of single-child groups as
   * one (`a/b/c`), `shownBy: true` answers per node the overview node that shows it (`shownBy`, ask each time), and
   * `ignoredSamples: n` cuts each list of ignored ids to `n` samples with the totals in `ignoredCounts`. Provisional
   * (ADR 0034, #356): `lenses: {name: {subgraph?, groups?, options?, configSet?, intent?, depth?}}` registers named viewpoints on the same graph
   * (the session keeps the last ones given) and `lens: name` applies one (the request's `options` merge with the lens's;
   * a key both give is refused); switching needs no new graph, and
   * `start: {carry: true}` carries places across the switch; `depth: n` in a lens cuts every path to its first `n` steps; Provisional (ADR 0050, step 1, #657): `subgraph: {seeds, expand?}` in a lens selects what the lens shows, evaluated before the grouping (`seeds` is `{subtree, depth?}` or `{query, params?, column?}`; `expand` is `{hops?, direction?, edgeTypes?, nodeKinds?, order?, limit?}`): the overview holds the members and the edges among them only, and its `subgraph` says what was selected (`q`, `members`, `edges`, `bound`); `focus: nodeId` (with an earlier overview)
   * anchors that node (and its linked neighbours in its new group) at their earlier places while the rest settles around;
   * the answer's `focusHeld` says whether it held (else `focusDisplacement`). The client resends the registered lenses with every request
   * that names a lens. Provisional (ADR 0034, #376): `options.groups[node]` may be a list of paths (multiple membership): the first
   * is the primary place, each other path gets a reference leaf (kind `reference`, id `ref:<group>:<node>`) listed in the answer's
   * `references: {reference, of}` (indices into `ids`). Provisional (ADR 0034 section 13, #530): the default is `containment: {split: 120}` (absent; `false` is the communities mode of the old default); `options.containment: true` or `{split: N}` makes the hierarchy the canonical
   * containment (`parentId`); communities divide only a container with more than N children (`true` and `{}`: none, whatever the request's `nodeBudget`),
   * and a graph without any containment as `communities` says. Provisional (ADR 0034 section 15, #464): `options.referenceEdges: 'attributed'` (needs a list of
   * paths in `groups`) draws an edge at the reference of a node whose group is deepest in common with the other end, once and in its logical direction (default `'none'`: every
   * edge at the primary place); `stats.references` counts the reference leaves in `stats.nodes`. `focus` on a reference id anchors that reference's place (it needs an earlier place
   * of that id); `details` and `find` on a lens view answer for the node of a reference, with `place` naming the reference. A node with places in a group and in an ancestor or
   * descendant of it is refused. Provisional (ADR 0034 section 14, #532): `leafShape: 'box'` draws the leaves as boxes without ports or rows (`boxWidth` and `boxHeight` in the answer, sizes
   * from `options.boxWidth` and `options.boxHeight`, default 40 by 24; a leaf's `r` is the half diagonal; parallel edges of one direction are merged with their count in `edgeWeight` and the ids and kinds of the edges each such line stands for in `mergedEdges`, `edgeData` implied; not with `edgeIds`
   * or `options.nodeRadius`). Second step (level 3): `leafShape: 'ports'` with `nodeRows` (`{nodeId: [{id, width, height}]}`) sizes a leaf by its rows and adds `ports` to the answer: the graph's declared ports on the box sides
   * (`ids`, `node`, `side`, `x`, `y`) and the port each edge attaches to (`edgeSource`, `edgeTarget`, -1 for none); the answer is whole (`positionsOnly` is not honoured). */
  layOut(request?: OverviewSessionRequest): Promise<OverviewAnswer>;
  /** Provisional: the paths between two nodes of the overview's graph, read only (`GraphTrace`). */
  trace(from: string, to: string, init?: {mode?: 'shortest' | 'all'; edgeKinds?: string[]}): Promise<ReadAnswer<GraphTrace>>;
  /** Provisional: the nodes within `hops` of a node (or of each of a list) of the overview's graph, read only. */
  neighbourhood(
    nodeId: string | string[],
    init?: {hops?: number; direction?: 'out' | 'in' | 'both'; edgeKinds?: string[]},
  ): Promise<ReadAnswer<GraphNeighbourhood>>;
  /** Provisional (#490): `open` in pictures (`overviewProgressively`): the first within a node budget, then refinements; a later request of this session ends it. */
  openProgressively(graph: Graph, request?: OverviewSessionRequest, init?: ProgressiveOverviewInit): Promise<OverviewAnswer>;
  /** Provisional (#490): `layOut` in pictures (`overviewProgressively`). */
  layOutProgressively(request?: OverviewSessionRequest, init?: ProgressiveOverviewInit): Promise<OverviewAnswer>;
  /** The last overview, or null. */
  readonly overview: OverviewAnswer['overview'] | null;
  /** Whether the graph stays in the engine. */
  readonly resident: boolean;
  /** Ends the session and frees the graph in the engine. */
  close(): Promise<void>;
}

/**
 * Provisional (#490): what `overviewProgressively` tells about each picture.
 */
export interface OverviewPictureInfo {
  /** 0 for the first (cheapest) picture. */
  step: number;
  /** The whole overview: no node budget was left to cut (the last picture, or an earlier one the budget did not cut). */
  final: boolean;
  /** The nodes the picture shows, and how many the whole hierarchy has. */
  shown?: number;
  total?: number;
}

/** Provisional (#490): the options of `overviewProgressively` and of the sessions' `openProgressively` / `layOutProgressively`. */
export interface ProgressiveOverviewInit {
  /**
   * The node budgets of the pictures before the whole one, in order (default `[2000]`: a picture of at most 2000 nodes, then the
   * whole overview). Each is an `OverviewRequest.nodeBudget`; the whole picture follows the last one.
   */
  budgets?: number[];
  /** Called with every accepted picture, the first one as soon as it is there. */
  onPicture?(answer: OverviewAnswer, info: OverviewPictureInfo): void;
  /** Return false to drop the remaining pictures (the call then answers `{ok: false, stale: true}`). Default: always true. */
  isCurrent?(): boolean;
  /**
   * Whether to send `refines` (the layout version of the picture before) with every refinement, so the engine refuses it when its
   * session has accepted another overview since. Default true; sessions without an engine-side session set it false.
   */
  versioned?: boolean;
}

/**
 * Provisional (#490): an overview in pictures: a first one within a node budget (`nodeBudget`; the rest below collapsed containers is
 * listed in the answer's `cut`), then refinements that continue by id (`start: {carry: true}`) up to the whole overview. `layOut` answers
 * one overview request (an overview session's `layOut`, a lens view's `overview`). Resolves with the last accepted answer, or the first
 * refused one (a stale refinement answers `stale: true`). Works the same on the WASM engine, the native adapter and a backend.
 */
export function overviewProgressively(
  layOut: (request: OverviewSessionRequest) => Promise<OverviewAnswer>,
  request?: OverviewSessionRequest,
  init?: ProgressiveOverviewInit,
): Promise<OverviewAnswer>;

/**
 * Creates an overview session on an engine `run`; `resident` as for `createSession`. Without a resident session the client
 * decides whether a continuation keeps the last clusters from the options that make them (`communities`,
 * `communityAlgorithm`, `communityResolution`, `satellites`, `groups`, `hubs`, `compressGroups`, `containment`,
 * `referenceEdges`, `canonicalOrder`, or the `lens`'s). Not among them: `workBudget`. A small `workBudget` can make the engine rebuild its
 * hierarchy where the client keeps the clusters and converts the start to places by id, so the two sessions can then differ in the work they report.
 */
export function createOverviewSession(
  run: (Run | ((request: EngineRequest) => Promise<EngineResponse>)) & {
    openSession?: () => ResidentSession | Promise<ResidentSession>;
  },
  init?: {
    resident?: boolean | 'auto';
    /**
     * Provisional (ADR 0019, step 4): the overview's numbers (`parent`, `x`, `y`, `r`, `kind`, `edges`, `links`, and
     * with `edgeData` `edgeKind` and `edgeWeight`, with `containerStats` its arrays, in `overview.containerStats`) as typed arrays instead of JSON arrays, moved without JSON (copied once out of the engine's memory, transferred from a
     * worker). Needs a resident session in an engine that offers `overview` (WASM, a worker); an answer says so
     * otherwise. Default false: the arrays are plain, as before. Typed arrays index like arrays; a `start` built from
     * them is sent as plain arrays.
     */
    columns?: boolean;
  },
): OverviewSession;

/** The most nodes an import selects for its view; the default of `Session.import`'s limit. */
export const MAX_VIEW_LIMIT: number;

/** Provisional (ADR 0052): a bounded walk for the store: from the frontier, follow edges of `types` in `direction` up to `hops`. */
export interface ReachPlan {
  op: 'reach';
  from: Array<{id: string; level: number}>;
  direction: 'out' | 'in';
  types: string[] | null;
  hops: number;
  endKinds?: string[];
}

/** Provisional (ADR 0052): the engine's token for a continuation: bound to the query, the plan and the store revision. */
export interface ContinueToken {
  q: string;
  p: string;
  storeRevision: number | string;
  n: number;
}

/** Provisional (ADR 0052): `demand.continue`: `limit` is the most rows one call returns; `after` the cursor of the page to ask for. */
export interface ContinueStep {
  token: ContinueToken;
  plan: ReachPlan;
  limit?: number;
  after?: {level: number; id: string};
}

/** Provisional (ADR 0052): what the host sends back: the rows of every page so far, in order; `more` when the store has more. */
export interface ContinuedRows {
  token: ContinueToken;
  rows: Array<{id: string; level: number; kind: string}>;
  more?: {after: {level: number; id: string}};
  ran: {statements: number; levels: number};
}

/**
 * Provisional (ADR 0052 section 6): where a query on a scope session stands, with `demand.continuation`. `phase` says what the host does
 * next. Facts are exact; `estimate` is a lower bound and never exact. There is no duration: time the call yourself.
 */
export interface QueryProgress {
  phase: 'blocks' | 'store' | 'resume' | 'done';
  reason?: 'frontier' | 'continuation' | 'page';
  round: number;
  maxRounds?: number;
  pending: {blocks?: number};
  store?: {statements: number; levels: number};
  estimate?: {kind: 'blocks' | 'rows'; value: number; bound: 'atLeast'; exact: false};
}


/**
 * Provisional (#913): THE column contract, the columns of `arqlet_model::GraphColumns` (camelCase here, snake_case in Rust). Every
 * node column has one entry per node (`nodeIds`), every edge column one per edge (`edgeIds`); a missing column is empty, so a batch
 * of nodes alone leaves the edge columns out. `nodeParents` is null for a node at the top level, `edgeTargets` null for an unresolved
 * edge (left out at the seal, as `import` leaves it out), `edgeWeights` null (or the whole column left out) for no weight.
 */
export interface ColumnBatch {
  nodeIds?: string[];
  nodeKinds?: string[];
  nodeLabels?: string[];
  nodeParents?: Array<string | null>;
  edgeIds?: string[];
  edgeKinds?: string[];
  edgeSources?: string[];
  edgeTargets?: Array<string | null>;
  edgeWeights?: Array<number | null>;
}

/** Provisional (#913): the binary frame of a column batch (little-endian `u32` columns and one string table), the body of a framed `build` `append` with `bytes: true`. Throws for a column of the wrong length or an entry of the wrong type. */
export function encodeColumnBatch(columns: ColumnBatch): Uint8Array;

/** Provisional (#588): what a refused `build` `append` answers. */
export type BuildRefusal =
  | {ok: false; error: string; expected?: number; got?: number; cap?: number; held?: number; wanted?: number; bytes?: number; scope?: 'build' | 'process'}
  /** Provisional (#838): the call was cancelled (a native engine's token or the signal); the buffer is as it was, and the same batch can be sent again. */
  | {ok: false; error: 'cancelled'; cancelled: true};

/**
 * Provisional (#838, ADR 0045 I12): an `AbortSignal` of an `append`. A native engine stops the call before it changes the buffer; a WASM
 * engine on this thread runs the call to its end and the aborted signal discards the answer, so the batch may be in: send it again with
 * the same `seq` (a repeat of the same batch is taken once, `build.duplicate`). Never part of the request.
 */
export interface BuildSignal {
  signal?: AbortSignal;
}

/** Provisional (#588): one batch of the build buffer. */
export interface BuildBatch {
  seq: number;
  buildId?: number;
  /** Provisional (#913): the nodes and edges as columns (the column contract), as JSON; `build.appendColumns` sends them as a frame. */
  columns?: ColumnBatch;
  /** Provisional (#913): port rows (as the `ports` of a graph), sorted by id at the seal. */
  ports?: Array<Record<string, unknown>>;
  /** Provisional (#913): edge-port rows (as the `edgePorts` of a graph), sorted by edge id at the seal. */
  edgePorts?: Array<Record<string, unknown>>;
  nodes?: Array<{id: string; kind: string; label: string; parentId: string | null; shape?: string}>;
  edges?: Array<{id: string; kind: string; source: string; target: string | null; weight?: number}>;
  /** Properties by entity id; a later batch's value of a key wins. */
  payload?: {nodes?: Record<string, Record<string, unknown>>; edges?: Record<string, Record<string, unknown>>};
}
export type BuildAnswer =
  | {ok: true; build: {open: true; buildId: number; next: number; nodes: number; edges: number; bytes: number; cap?: number; duplicate?: true}}
  | {ok: false; error?: string};

/** Provisional (#592): the request fields of `exportRows` and `diffRows`. */
export interface RowPageRequest {
  limit?: number;
  cursor?: string | null;
  expectedRevision?: number;
  expectedContentRevision?: number;
  /** Provisional (ADR 0057): read the revision held under this key (`hold()`) instead of the session's. */
  hold?: string;
  /** The host's clock in milliseconds (added for a read that names a hold). */
  nowMs?: number;
  /**
   * Provisional (ADR 0057, D5): the row kinds, default `['node', 'edge']`. `membership` is one row per (dimension, group, node) pair,
   * its id the three joined with NUL. `unresolvedEdge` needs the session to have kept them (the import's `appearance.openEnds` not
   * `hidden`, and no edit since added one), else the read is refused (`kind not kept`, with the omitted count). `graph` is refused (not built).
   * A base row of a kind not named is refused. The rows of each kind follow in the order node, edge, membership, unresolvedEdge.
   */
  kinds?: RowKind[];
}
export type RowKind = 'node' | 'edge' | 'membership' | 'unresolvedEdge';
/** Provisional (ADR 0057, D1): what `hold` answers. */
export type HoldAnswer =
  | {ok: true; hold: string; revision: number; contentRevision: number; sequence: number; layoutVersion: number; bytes: number; expiresMs: number | null}
  | {ok: false; error: 'overBudget'; needBytes: number; budgetBytes: number | null; needCount: number; budgetCount: number}
  | {ok: false; error?: string};
/** Provisional (ADR 0057, D1): a hold that no longer exists is refused, never answered from another revision. */
export interface HoldGone {ok: false; error: 'gone'; hold: string; reason: 'released' | 'expired' | 'evicted' | 'restarted'; revision?: number}
/** Provisional (#592): a row's key and content hash. */
/** Provisional (#838): where the keys of a lookup index come from: `label`, or `payload:<key>` (a text property of the node's content; a node without one has no such key). `source` names the index (default `self`). */
export interface LookupIndexSpec {source?: string; name?: 'label' | `payload:${string}`; qualified?: 'label' | `payload:${string}`}
/** Provisional (#838): the answer of `lookup`. */
export interface LookupAnswer {
  ok: true;
  text: string;
  count: number;
  ambiguity: number;
  perSource: Record<string, number>;
  matches: Array<{source: string; id: string; kind: string; name?: string; qualifiedName?: string; by: Array<'id' | 'name' | 'qualifiedName'>}>;
  truncated?: true;
  stale?: string[];
}
/** Provisional (#845, ADR 0058): the request of `join`. */
export interface JoinRequest {
  reference: 'label' | `payload:${string}`;
  kinds?: string[];
  by?: Array<'id' | 'name' | 'qualifiedName'>;
  crossSessionOnly?: boolean;
  maxCandidatesPerKey?: number;
  maxRows?: number;
  /** The most work (references read plus candidates materialised; default 50 000 000, at most 4 000 000 000); over it the join is refused `overBudget` with `limit: 'maxWork'`. */
  maxWork?: number;
  /** The index keys an earlier answer named (`indexes`): a source asked whose key differs, is gone or is not named is refused `stale`. */
  expectedIndexes?: Record<string, string>;
}
/** Provisional (#845, ADR 0058): the answer of `join`. */
export interface JoinAnswer {
  ok: true;
  edges: Array<{from: string; ref: string; to: {source: string; id: string; kind: string}; by: Array<'id' | 'name' | 'qualifiedName'>; ambiguity: number}>;
  unresolved: Array<{from: string; ref: string}>;
  /** Distinct references per node, counted over all nodes asked. */
  references: number;
  /** References that resolved to more than one node (all of them are edges). */
  ambiguousReferences: number;
  droppedKeys: number;
  droppedPairs: number;
  /** The sources asked, by name. */
  sources: string[];
  /** The indexes this answer read: the content key (equal for equal content, the same on every platform) and the entries. */
  indexes: Record<string, {key: string; entries: number}>;
  /** The state of the session's own source the answer was made at. */
  asOf: {sequence: number; contentRevision: number};
  stale?: string[];
}
export interface RowKey {kind: RowKind; id: string; hash: string}
export interface RowExport extends RowKey {row: Record<string, unknown>}
export type RowDiff =
  | (RowExport & {op: 'add'})
  | (RowExport & {op: 'change'; from: string})
  | (RowKey & {op: 'remove'});
/** Provisional (#588): the body of a `change` that `rowsToChange` makes (without `op`); both parts are left out when empty. */
export interface RowsChange {patch?: Record<string, unknown>; payload?: {set?: Record<string, unknown>; unset?: Record<string, unknown>}}
export interface RowPage<R> {ok: true; hashVersion: 1; revision: number; contentRevision: number; rows: R[]; next: string | null}
/**
 * Provisional (#753, ADR 0049 addendum): a grouping step of a lens (`lens.grouping[i]`, operation `lens`) that groups by the rows of
 * a Cypher query. Each row puts the node of the column `member` into the group of the column `group` (a string: the group
 * `query:<text>`; or a node: that node is the group). A member in several rows has its first row (in the result order: the host
 * controls it with `ORDER BY`; without one, the query layer's deterministic order) as its primary place and the later rows as references.
 * A member without a row is in the group `none:<step>`. The query runs over the nodes the lens's `filter` keeps and the edges between
 * them, with the query layer's limits, over the model fields of the nodes and the properties of the content (a session's, or
 * `content: {nodes, edges}` in a stateless `lens` request), as the operation `query` reads them. Needs the cargo feature `query` of the engine; a write query, a query over the limits, a syntax error, missing
 * columns, a `member` that is no node and a `group` that is neither a non-empty string nor a node are refused.
 */
export interface LensQueryGroupingStep {by: 'query'; query: string}
