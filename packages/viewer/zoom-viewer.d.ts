import type {Scene} from '@arqlet/contracts';
import type {OverviewModel, OverviewView} from './overview.js';
import type {OverviewRenderer, OverviewRendererOptions} from './overview-gl.js';
import type {SceneBackend} from './scene-renderer.js';
import type {SceneView, SceneViewOptions, SceneNearLayer} from './scene-view.js';
import type {HandOverThresholds, HandOverState} from './zoom-handover.js';

type NavigationHandlers = Omit<NonNullable<Parameters<typeof import('./overview-gl.js').bindOverviewNavigation>[2]>, 'onClick' | 'onHover'>;

export interface ZoomViewerOptions {
  /** The overview model; or call `setOverview` later. */
  overview?: OverviewModel;
  /** Options of the overview renderer (`createOverviewRenderer`); its `onView` is called too. */
  overviewOptions?: OverviewRendererOptions;
  /** Handlers of the overview's navigation: `onDoubleClick`, `onNodeDrag`, `draggable`, `lens`, `idle`. Click and hover are `onSelect` and `onHover`. */
  navigation?: NavigationHandlers;
  /** The clusters that are drawn structured and may be handed over to (ids), asked at every view change. Default none. */
  candidates?: () => Iterable<string>;
  /**
   * The scene of a cluster, asked when its disc covers the view and cached per revision. A missing (null/undefined) or failed answer is remembered per revision (not asked every frame) until `invalidate` or `setRevision`. A scene whose request
   * belongs to an older revision, or that `sceneRevision` places in another one, is discarded (`onStale`).
   */
  sceneFor?: (clusterId: string, info: {revision: number}) => Scene | null | undefined | Promise<Scene | null | undefined>;
  /** The revision a scene belongs to, for hosts that stamp their scenes (a scene's own `revision` is its snapshot's, not compared). Default: none. */
  sceneRevision?: (scene: Scene) => number | undefined;
  /** The overview's revision (default 0); a change discards cached scenes (`setRevision`, `setOverview`). */
  revision?: number;
  /** Whether the hand-over is on (boolean or function, asked at every view change). Default true. */
  enabled?: boolean | (() => boolean);
  /** Default {enter: 1.05, leave: 0.95}. */
  thresholds?: Partial<HandOverThresholds>;
  /** The near layer of the scene view: the SVG layer's options (`svg`), the element budget and size threshold, or the host's own layer (`layer`, as `SceneViewOptions.near`). */
  near?: {svg?: boolean | Partial<import('./svg.js').RenderSvgOptions>; budget?: number; minPixels?: number; hysteresis?: number; layer?: SceneNearLayer};
  /** More options of the scene view (`style`, `state`, `margin`, …), its clear `background` and the CSS background and element id of its host. */
  scene?: Omit<SceneViewOptions, 'near' | 'backend' | 'view' | 'onView' | 'svg' | 'budget' | 'minPixels' | 'hysteresis'> & {hostBackground?: string; hostId?: string};
  /** The far layer's backend (`openZoomViewer` asks for one); also the overview's when it is WebGPU. */
  backend?: SceneBackend;
  /** The element the scene view's host is added to. Default the canvas's parent. */
  container?: HTMLElement;
  /** Arrow keys pan and `+`/`-` zoom while the canvas has focus (it gets `tabindex=0` if it has none). Default true. */
  keyboard?: boolean;
  /** Two-finger pinch on touch screens. Default true. */
  pinch?: boolean;
  /** A cluster was selected by a click (id null: none). */
  onSelect?: (clusterId: string | null, index: number, event: PointerEvent) => void;
  onHover?: (clusterId: string | null, index: number, event: PointerEvent) => void;
  /** The scene view of a cluster took over. */
  onEnter?: (clusterId: string, info: {backend: string; sceneView: SceneView}) => void;
  /** The overview took back (`reason`: 'zoom-out', 'api', 'stale', or 'replaced' when `setOverview` dropped an open scene view). */
  onLeave?: (clusterId: string, info: {reason: string}) => void;
  /** Every view change, in the overview's coordinates, and which renderer draws. */
  onView?: (view: OverviewView, drawer: 'overview' | 'scene') => void;
  /** A scene was discarded because it no longer belongs to the current revision. */
  onStale?: (info: {clusterId: string; requested: number; current: number; sceneRevision?: number; reason?: 'invalidated'}) => void;
  onError?: (error: unknown, clusterId?: string) => void;
  /** Replaceable parts (tests, hosts with their own renderers). */
  deps?: Partial<{createOverviewRenderer: typeof import('./overview-gl.js').createOverviewRenderer; bindOverviewNavigation: typeof import('./overview-gl.js').bindOverviewNavigation; openSceneView: typeof import('./scene-view.js').openSceneView; bindSceneNavigation: typeof import('./scene-renderer.js').bindSceneNavigation}>;
}

/** Provisional (#306, ADR 0025 O4): the overview and the scene views of its clusters as one zoomable view. */
export interface ZoomViewer {
  /** The overview renderer (null before `setOverview`): for morphs, state, picking. */
  readonly overview: OverviewRenderer | null;
  /** The scene view of the cluster handed over to, or null. */
  readonly sceneView: SceneView | null;
  readonly state: HandOverState;
  readonly drawers: {overview: boolean; scene: boolean};
  /** The cluster whose scene view covers the overview, or null. */
  readonly cluster: string | null;
  readonly revision: number;
  readonly paused: boolean;
  /** The view of whichever renderer draws, in its own coordinates. */
  readonly view: OverviewView | null;
  setView(view: OverviewView): void;
  /** A new overview model: the renderer is built again, the scene cache is cleared (also at the same revision), and a scene view open on the old one is dropped with `onLeave(id, {reason: 'replaced'})`. `handOver: false` keeps a (rough) overview from handing over, `interactive: false` from selecting and hovering. */
  setOverview(model: OverviewModel, options?: {renderer?: OverviewRendererOptions; navigation?: NavigationHandlers; handOver?: boolean; interactive?: boolean; revision?: number}): OverviewRenderer;
  setLook(mode: 'cluster' | 'scene'): void;
  setNavigation(handlers: NavigationHandlers): void;
  /** A new revision: cached scenes are dropped; an open scene view hands back at once. */
  setRevision(revision: number): void;
  invalidate(clusterId?: string): void;
  /** Hands over to a cluster now (it must be drawn structured and `sceneFor` must give a scene); false when it did not. */
  enter(clusterId: string): Promise<boolean>;
  leave(): void;
  pause(): void;
  resume(): void;
  resize(): void;
  destroy(): void;
}

export function createZoomViewer(canvas: HTMLCanvasElement, options?: ZoomViewerOptions): ZoomViewer;
/** With the best backend this browser offers (WebGPU, WebGL 2, WebGL 1). `prefer: 'webgl2'` skips WebGPU. */
export function openZoomViewer(canvas: HTMLCanvasElement, options?: ZoomViewerOptions & {prefer?: 'webgl2' | 'svg'}): Promise<ZoomViewer>;
