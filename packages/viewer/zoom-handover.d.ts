import type {OverviewModel, OverviewView} from './overview.js';
import type {Scene} from '@arqlet/contracts';

export interface HandOverThresholds {
  /** The disc covers the view at this coverage or more: the scene view takes over. Default 1.05. */
  enter: number;
  /** The scene view hands back when the matching overview view covers by less than this. Default 0.95. */
  leave: number;
}
export const HAND_OVER: HandOverThresholds;
export type ViewTransform = {centreX: number; centreY: number; scale: number};

/** Provisional (#306): how well cluster `i`'s disc covers a view of `width` by `height` CSS pixels (at least 1 when all four corners lie inside it). */
export function coverage(overview: {x: ArrayLike<number>; y: ArrayLike<number>; r: ArrayLike<number>}, i: number, view: ViewTransform, width: number, height: number): number;
export function thresholdsOf(given?: Partial<HandOverThresholds>): HandOverThresholds;
export function mayHandOver(state?: {enabled?: boolean; paused?: boolean; orbit?: unknown; galaxy?: boolean; lens?: unknown}): boolean;
export function enterDecision<T extends {id: string; index: number | undefined}>(overview: {x: ArrayLike<number>; y: ArrayLike<number>; r: ArrayLike<number>}, candidates: Iterable<T>, view: ViewTransform, width: number, height: number, thresholds?: Partial<HandOverThresholds>): T | null;
/** The overview view to hand back at, or null to stay in the scene view. */
export function leaveDecision(model: OverviewModel, i: number, scene: Scene, sceneView: ViewTransform, width: number, height: number, thresholds?: Partial<HandOverThresholds>): OverviewView | null;
export type HandOverState = 'overview' | 'entering' | 'scene' | 'leaving';
export function drawersOf(state: HandOverState): {overview: boolean; scene: boolean};
/** Whether a scene asked for under `requested` may no longer be applied at `current` (also when the scene's own `revision` differs). */
export function isStale(args: {requested: number; current: number; scene?: {revision?: number} | null}): boolean;
export function toSceneView(model: OverviewModel, i: number, scene: Scene, view: ViewTransform): ViewTransform;
export function toOverviewView(model: OverviewModel, i: number, scene: Scene, view: ViewTransform): OverviewView;
export function zoomAt(view: ViewTransform, px: number, py: number, deltaY: number, limits?: {minScale?: number; maxScale?: number}): ViewTransform;
export function pinchView(view: ViewTransform, from: [{x: number; y: number}, {x: number; y: number}], to: [{x: number; y: number}, {x: number; y: number}], limits?: {minScale?: number; maxScale?: number}): ViewTransform;
/** The view after a navigation key (arrows pan, `+` and `-` zoom), or null for any other key. */
export function keyView(view: ViewTransform, key: string, width: number, height: number): ViewTransform | null;
