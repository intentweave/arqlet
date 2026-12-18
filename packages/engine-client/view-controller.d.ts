import type {DetailsAnswer, FindAnswer, Graph, Hidden, Intent, NeighbourhoodAnswer, Scene, SceneNode, Snapshot, TraceAnswer} from '@arqlet/contracts';
import type {Demand, DetailTarget, PayloadAnswer, PayloadChange, PeekAnswer, ReadAnswer, RefineRun, Session, SessionResult} from './session.js';
import type {EngineRequest} from './wasm-client.js';

/**
 * Provisional: a view as a value (`bookmark`): the engine's intent, the highlight, the selection, and the digest of the
 * source graph as the view had it (with its changed shapes, directions, strategies, routing and ports). Whether it
 * belongs to a graph is answered by `openBookmark` (or the engine's `readBookmark`), not by comparing digests.
 */
export interface ViewBookmark {
  version: 1;
  digest: string | null;
  intent: Intent;
  highlight?: ViewHighlight extends infer H ? (H extends unknown ? Omit<H, 'answer'> : never) : never;
  selection?: DetailTarget;
}

/**
 * Provisional: what reading a bookmark against the current graph left out (`openBookmark` of a compact bookmark, or of a
 * forced one of another graph).
 */
export interface BookmarkReport {
  /** Whether the bookmark was made on this graph (not counting shapes, directions, strategies, routing and ports). */
  sameSource: boolean;
  /** Whether the view as imported that a compact bookmark was compared with is the one it was read with. */
  sameDefaults: boolean;
  /** The ids the bookmark names that the graph does not have. */
  missing: string[];
  /** The decisions left out, by kind (`collapsed`, `pins`, `partial`, `hidden`, `highlight`, `selection`, …) and id. */
  ignored: {field: string; id: string}[];
}

/** A bookmark as URL-safe text, and back (throws on text that is not one, such as a compact bookmark). */
export function encodeBookmark(bookmark: ViewBookmark): string;
export function decodeBookmark(text: string): ViewBookmark;

/** Provisional: where keyboard navigation goes (see `navigateScene`). */
export type NavigationDirection = 'left' | 'right' | 'up' | 'down' | 'parent' | 'child' | 'next' | 'previous' | 'out' | 'in';

/** The node of `scene` that `direction` leads to from `from` (without `from`, the first top-level node), or null. */
export function navigateScene(scene: Scene | null, from: string | null, direction: NavigationDirection): string | null;

/** What changed between two scenes, by id. */
export interface SceneDiff {
  nodes: {added: string[]; removed: string[]; changed: string[]};
  routes: {added: string[]; removed: string[]; changed: string[]};
}

/** Provisional: the highlight a view keeps until it is cleared; asked again after every change. */
export type ViewHighlight =
  | {kind: 'trace'; from: string; to: string; init?: {mode?: 'shortest' | 'all'; edgeKinds?: string[]}; answer: {ok: true} & TraceAnswer}
  | {
      kind: 'neighbourhood';
      nodeId: string | string[];
      init?: {hops?: number; direction?: 'out' | 'in' | 'both'; edgeKinds?: string[]};
      answer: {ok: true} & NeighbourhoodAnswer;
    };

/** Provisional: the state of a view controller (frozen; a new object after every change). */
/**
 * Provisional (#336): the details shown while the properties of the selection load (`properties: 'loading'`) or when loading
 * failed (`'error'`, `propertiesError`). Only what the scene or the search knows is present; a missing field is unknown, not
 * empty (`parents` absent: unknown, `[]`: top level; `shownAs` absent: unknown, `null`: hidden). Edge counts and the other
 * facts of `DetailsAnswer` come with the full answer.
 */
export interface StructuralDetails {
  ok: true;
  structural: true;
  properties: 'loading' | 'error';
  propertiesError?: string;
  node?: {id: string; kind?: string; label?: string; parents?: string[]; shownAs?: string | null;
    bounds?: {x: number; y: number; width: number; height: number} | null; collapsed?: boolean; properties: Record<string, never>};
  edge?: {id: string; kind?: string; source?: string; target?: string; properties: Record<string, never>};
}
/** Provisional (#336): `state.details`: the engine's full answer, or the structural details while its properties load. */
export type ProgressiveDetails = (DetailsAnswer & {ok: true}) | StructuralDetails;

/** Provisional (#338): formatted display content; never stored in the portable engine scene. */
export interface PropertyLine { key: string; text: string }
export type ViewScene = Omit<Scene, 'nodes'> & {nodes: Array<SceneNode & {propertyLines?: PropertyLine[]; propertyMode?: 'inside' | 'grow'}>};
export interface ShowPropertiesOptions {
  /** Selected additional property keys, or every property of each eligible visible node. */
  keys: string[] | 'all';
  mode: 'inside' | 'grow' | 'rows';
  /** Eligible visible leaves, in scene order; default 200. Containers/aggregations are excluded. */
  maxNodes?: number;
  /** Optional per-node property cap and global formatted-line cap. Omissions are reported in state.properties. */
  maxProperties?: number;
  maxLines?: number;
  format?: (key: string, value: unknown, node: SceneNode) => string | null | undefined;
}
export interface ViewProperties {
  keys: string[] | 'all'; mode: ShowPropertiesOptions['mode']; maxNodes: number;
  maxProperties?: number; maxLines?: number;
  shownLines: number; omittedLines: number; omittedNodes: number;
}

/** Provisional (#984): the engine's path through an element (`hoverFull`); node ids are the source graph's. */
export interface FullPath {
  target: {nodeId: string} | {edgeId: string};
  depth: number;
  /** For a line that stands for many edges: how many of them were not asked (only the first 8 are). */
  moreEdges?: number;
  nodes: string[];
  edges: string[];
  hops: Record<string, number>;
  distance: Record<string, number>;
  visible: {nodes: string[]; routes: string[]};
}

export interface ViewState {
  /** The session's snapshot (with a resident session only its state). */
  readonly snapshot: Snapshot | null;
  /** The scene to draw. */
  readonly scene: ViewScene | null;
  /** Provisional (#338): active property display and its bounded-view counts; null when off. */
  readonly properties: ViewProperties | null;
  /** What the last step changed in the scene, for animation. */
  readonly diff: SceneDiff | null;
  /** Whether a step is running or queued. */
  readonly busy: boolean;
  /** The last error, cleared by the next successful step. */
  readonly error: string | null;
  readonly highlight: ViewHighlight | null;
  /** The selected node or edge (`select`), or null. */
  readonly selection: DetailTarget | null;
  /** What the engine knows about the selection, asked again after every change; null without a selection. */
  readonly details: ProgressiveDetails | null;
  /** The last search (`find`) and its answer, or null. */
  readonly search: {query: string; answer: FindAnswer & {ok: true}} | null;
  /** The last `focus`: the node and the bounds of the box that shows it (null when hidden); `serial` counts requests. */
  readonly focus: {nodeId: string; bounds: {x: number; y: number; width: number; height: number} | null; shownAs: string | null; serial: number} | null;
  /** Provisional (ADR 0023, R1): the content's revision after the last `payload`, or undefined. */
  readonly contentRevision?: number;
  /** The look into a collapsed container (`peek`), or null; cleared by the next change. */
  readonly peek: {nodeId: string; answer: PeekAnswer & {ok: true}} | null;
  /** The refinement under way on the second engine (`refine`), or null; `shown` counts intermediate results applied. */
  readonly refining: {op: string; jobId: string; shown: number} | null;
  /** How the last refinement ended: applied, stale (the view had moved on), cancelled, or an error. */
  readonly refined: {op: string; applied: boolean; stale?: true; cancelled?: true; error?: string; optimization?: unknown} | null;
  /** Refinement results discarded because the view had changed. */
  readonly discarded: number;
  /** What the pointer is over (`hover`), or null. */
  readonly hover: DetailTarget | null;
  /** Provisional (#984): what the option `hoverPath` made of the hover over the scene (stage 1, no engine call), or null. */
  readonly hoverPath: unknown | null;
  /** Provisional (#984): the engine's full path through the hovered or clicked element (`hoverFull`, stage 2), or null. */
  readonly fullPath: FullPath | null;
  /** What the view hides (the last `filter`), in one form: keys and lists sorted, also after `back` and `forward`. */
  readonly hide: Hidden;
  readonly canBack: boolean;
  /**
   * Provisional (#795): how many entries the `back` stack holds, so a host can undo exactly its own step. A `filter` that
   * changes the view or a `reveal` of new ids adds one; the same `filter`, a `reveal` of shown ids and `select` add none;
   * `back` removes one (`forward` adds one again). Not the count of `steps`, which counts every settle.
   */
  readonly backDepth: number;
  readonly canForward: boolean;
  /** The names of the steps `back` and `forward` would undo and redo (such as `Open group-1`), or null. */
  readonly backLabel: string | null;
  readonly forwardLabel: string | null;
  /** How many steps changed the scene since the import. */
  readonly steps: number;
}

/** A step's answer: the engine's, or `cancelled` when `cancel()` dropped it before it started. */
export type ViewResult = SessionResult & {
  cancelled?: boolean;
  /** `back` / `forward` (#148): false when the kept snapshot came back with its geometry, true when the view was laid out again. */
  relaidOut?: boolean;
};

/**
 * Provisional (request 31): a headless view controller over a layout session. `subscribe` and `getState` fit React's
 * `useSyncExternalStore`. Steps run one after the other.
 */
export interface ViewController {
  getState(): ViewState;
  subscribe(listener: () => void): () => void;
  import(graph: Graph, init?: {limit?: number; options?: Record<string, unknown>}): Promise<ViewResult>;
  open(id: string): Promise<ViewResult>;
  close(id: string): Promise<ViewResult>;
  toggle(id: string): Promise<ViewResult>;
  /** Provisional (#825): opens every container; with `depth` d, every container at levels 0 to d-1 (0 is the top level; closed ones that hide inner ones open too), the levels below stay as they are. One request, one layout, one step for `back`. */
  expandAll(options?: {depth?: number}): Promise<ViewResult>;
  /** Provisional (#825): closes every container: one request, one layout, one step for `back`. */
  collapseAll(): Promise<ViewResult>;
  /** The next `count` (default `page`) children of a `+N more` box, or the first page of a collapsed container; `container` or `rest:<container>`. */
  showRest(container: string, count?: number): Promise<ViewResult>;
  /** Provisional: all hidden direct children of a visible container, community or `rest:<container>`, in one step. Refuses above maxChildren (default 500); never silently truncates. Nested collapse decisions and filters are retained. */
  showAll(container: string, options?: {maxChildren?: number}): Promise<ViewResult>;
  /** Provisional (#338): display properties of visible leaves on a resident content session. null removes the display and restores owned sizes/rows; content remains cached. */
  showProperties(options: ShowPropertiesOptions | null): Promise<ViewResult & {unsupported?: boolean; stale?: boolean}>;
  reveal(nodeIds: string[], init?: {partial?: boolean}): Promise<ViewResult>;
  filter(hide?: Hidden): Promise<ViewResult>;
  trace(from: string, to: string, init?: {mode?: 'shortest' | 'all'; edgeKinds?: string[]}): Promise<ReadAnswer<TraceAnswer> & {cancelled?: boolean}>;
  neighbourhood(
    nodeId: string | string[],
    init?: {hops?: number; direction?: 'out' | 'in' | 'both'; edgeKinds?: string[]},
  ): Promise<ReadAnswer<NeighbourhoodAnswer> & {cancelled?: boolean}>;
  /** Opens the groups the highlight passes through. */
  revealHighlight(): Promise<ViewResult>;
  clearHighlight(): void;
  /** Selects a node or an edge (or nothing): `state.details` holds the engine's facts about it, kept up to date. With `resolveDemand` and a demand answer it resolves at once with the structural details; the properties follow (`whenLoaded`). */
  select(target: DetailTarget | null): Promise<ViewResult>;
  /** Provisional (#336): resolves when the selection's properties are published (the details, or `{ok: false, cancelled: true}` when the selection or view changed first); at once when none load. */
  whenLoaded(): Promise<ProgressiveDetails | {ok: false; cancelled?: true; error?: string} | null>;
  /**
   * Provisional (#336): loads the rows of nodes and edges through `resolveDemand` ahead of a selection, once per revision.
   * `{ok: false, unsupported: true}` without `resolveDemand`.
   */
  prefetch(ids: {nodeIds?: string[]; edgeIds?: string[]}): Promise<{ok: boolean; loaded?: number; error?: string; unsupported?: true}>;
  /** What the pointer is over (no engine call; with `resolveDemand` the element is prefetched after `prefetchDelay`). */
  hover(target: DetailTarget | null, scene?: ViewScene): void;
  /**
   * Provisional (#984, stage 2): the path through a node or a route over the whole graph (`neighbourhood` before and after
   * it, `depth` hops, default 4), in `state.fullPath`. Read only; discarded when a step or another request came in meanwhile
   * (`{ok: false, cancelled: true}`); a new scene clears it. `null` clears it.
   */
  hoverFull(target: {nodeId: string} | {edgeId: string} | null, options?: {depth?: number; edgeKinds?: string[]; maxSteps?: number; overBudget?: 'error' | 'answer'; scene?: ViewScene}): Promise<(FullPath & {ok: true}) | {ok: false; cancelled?: true; error?: string} | {ok: true; cleared: true}>;
  /** Clears `state.fullPath`. */
  clearFullPath(): void;
  /** Finds nodes by label or id, also hidden ones (`state.search` until `clearSearch`). */
  find(query: string, init?: {limit?: number; nodeKinds?: string[]}): Promise<ViewResult>;
  clearSearch(): void;
  /** A look into a collapsed container without opening it (`state.peek`; not a step for `back`). */
  peek(nodeId: string, init?: {limit?: number}): Promise<ViewResult>;
  closePeek(): void;
  /** Provisional (ADR 0023, R1): changes the session's content and refreshes `state.details`; not a step for `back`. */
  payload(change: PayloadChange): Promise<PayloadAnswer | {ok: false; error?: string; cancelled?: boolean}>;
  /** Opens what hides `nodeId` (a step for `back`), selects it, and sets `state.focus` for the host's camera. */
  focus(nodeId: string, options?: {reveal?: boolean; partial?: boolean}): Promise<ViewResult>;
  /**
   * Refines the view on the second engine (`refine`): `{op: 'refine'}` by default, `refineProgressive` or
   * `structuredRefine`; applied only if the view is still the one it started from. Not a step for `back`.
   */
  refine(
    request?: {op?: 'refine' | 'refineProgressive' | 'structuredRefine'; [field: string]: unknown},
    options?: {onApplied?: (snapshot: Snapshot, info: {final: boolean; shown: number}) => void},
  ): Promise<ViewResult>;
  /** Stops the refinement under way; its later results are dropped. */
  cancelRefinement(): void;
  /** Moves the selection the way `direction` says and sets `state.focus` (nothing opened, not a step for `back`). */
  navigate(direction: NavigationDirection): Promise<ViewResult | {ok: false; none: true; collapsed?: boolean}>;
  /** The view as a value to keep or share (`encodeBookmark` for a URL; `compactBookmark` for a short one). */
  bookmark(): Promise<{ok: true; bookmark: ViewBookmark} | {ok: false; error?: string; cancelled?: boolean}>;
  /**
   * Provisional: the view as a short text for a URL (`b1.…`): what differs from the view as imported, with the highlight
   * and the selection. `openBookmark` opens it.
   */
  compactBookmark(): Promise<{ok: true; text: string} | {ok: false; error?: string; cancelled?: boolean}>;
  /**
   * Opens a bookmark (a step for `back`), a value or a text. Another graph's long form is refused unless `force` (a graph
   * that differs only in shapes, directions, strategies, routing and ports is the same one, and the bookmark's are
   * restored); a compact one, and a forced one of another graph, restores what the graph has and reports the rest
   * (`BookmarkReport`).
   */
  openBookmark(bookmark: ViewBookmark | string, options?: {force?: boolean}): Promise<ViewResult & Partial<BookmarkReport>>;
  back(): Promise<ViewResult>;
  forward(): Promise<ViewResult>;
  /** Any other change of the protocol, remembered for `back` under `label`. */
  apply(
    request: Omit<EngineRequest, 'snapshot' | 'expectedRevision' | 'expectedLayoutVersion'> & {op: string},
    label?: string,
    /** `merge`: a follow-up of the last change, remembered in its entry. */
    options?: {remember?: boolean; merge?: boolean},
  ): Promise<ViewResult>;
  /**
   * Continues from a snapshot the host made; with `forget` the history and the highlight start empty, with `remember` (a
   * label) the change from the previous snapshot is remembered for `back`.
   */
  adopt(snapshot: Snapshot, options?: {forget?: boolean; remember?: string | null}): Promise<ViewResult>;
  /**
   * Provisional (#403): continues on the session's own current state, which a host moved to a new revision (the cache entry's
   * session under `cache.view`): nothing is exported or loaded, the view is drawn again. History stays. `{ok: false}` without a snapshot.
   */
  resync(): Promise<ViewResult>;
  /** Drops the steps queued and not started; a step under way finishes. */
  cancel(): void;
}

export function createViewController(session: Session, options?: {page?: number; historyLimit?: number; scenes?: boolean; detailLimit?: number; refine?: RefineRun; publicationInterval?: number; keepGeometry?: boolean;
  /** Provisional (#336): loads what a demand answer of `details` names (`demand => cache.resolve(sourceId, demand)`). */
  resolveDemand?: (demand: Demand) => Promise<unknown>;
  /** Provisional (#984): `(scene, target) => path` run on every hover over the scene, its answer in `state.hoverPath` (the viewer's `hoverPath`). */
  hoverPath?: (scene: ViewScene, target: DetailTarget) => unknown | null;
  /** Provisional (#336): demands resolved for one details request (default 4). */
  demandRounds?: number;
  /** Provisional (#336): ms to wait on a hover before its element is prefetched (default 150). */
  prefetchDelay?: number;
  /** Provisional (#336): load the rows of the visible nodes in batches after every scene (default off). */
  prefetchVisible?: boolean | {maxNodes?: number; batchSize?: number};
  /** Provisional (#336): ids one prefetch looks at (default 500). */
  maxPrefetchIds?: number;
  /** Provisional (#338): text-only dimensions in layout units (12px property text, 16-unit lines in the supplied viewer). Required for grow; optional for rows. The controller adds padding/header; an omitted height means 16 per line. */
  measureText?: (lines: string[], node: SceneNode) => {width: number; height?: number} | Promise<{width: number; height?: number}>;
}): ViewController;

export function sceneDiff(before: Scene | null, after: Scene | null): SceneDiff;
