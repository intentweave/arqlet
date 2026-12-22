import type {Scene, SceneNode, SceneRoute} from '@arqlet/contracts';

/** Provisional (#1064, ADR 0047 section 9.8). A node of an intermediate scene: `opacity` (below 1 only) follows the growth of an entering or the folding of a leaving node. */
export type TransitionNode = SceneNode & {opacity?: number};
/** A route of an intermediate scene; `opacity` (below 1 only) for a route on one side only. */
export type TransitionRoute = SceneRoute & {opacity?: number};
/**
 * An intermediate scene: an ordinary scene for `renderSvg` and `sceneToSvg`, but a drawing and not a contract value: it has no
 * `revision` or `layoutVersion`, never store or send it. While moving it holds only nodes, routes and bounds (empty ports,
 * labels and crossings, no optional field).
 */
export type TransitionScene = Omit<Scene, 'revision' | 'layoutVersion' | 'nodes' | 'routes'> & {nodes: TransitionNode[]; routes: TransitionRoute[]};

/** `{anchor}`: translate `to` so the node's centre is the same in both; `"shared"`: least squares over the shared leaves' centres for a translation and one uniform scale (centroid of the matched boxes with fewer than two shared leaves); `"none"`. */
export type TransitionAlign = {anchor: string} | 'shared' | 'none';
export interface TransitionOptions {
  /** Maps t to the progress (default linear; `smoothstep` is exported). Applied inside 0 < t < 1 only. */
  ease?: (t: number) => number;
  /** `"straight"` (default): a segment between the borders of the moving boxes; `"interpolate"`: interpolated points where both routes have as many; `"orthogonal"`: interpolated points where both routes have as many points and every segment runs the same way (horizontal or vertical) in both, else a horizontal-vertical-horizontal (or vertical) route between the moving boxes: never a diagonal. */
  routes?: 'straight' | 'interpolate' | 'orthogonal';
  /** Default `"shared"`. */
  align?: TransitionAlign;
}
/** p -> scale * p + (dx, dy), the map of `to` onto `from`. */
export interface TransitionMap {scale: number; dx: number; dy: number}
export interface SceneTransition {
  readonly from: Scene;
  /** `to` after the alignment (`to` itself when the map is the identity). Boxes for a camera of the beat after the transition come from this scene. */
  readonly to: Scene;
  readonly transform: TransitionMap;
  /** A pure function of t (clamped to 0..1): `from` itself at 0, the aligned `to` at 1, a TransitionScene between. */
  at(t: number): Scene | TransitionScene;
}
export const smoothstep: (t: number) => number;
/** The map of `to` onto `from` for `align` (default `"shared"`). Throws for an anchor that is not in both scenes. */
export function alignment(from: Scene, to: Scene, align?: TransitionAlign): TransitionMap;
/** Provisional (#1064). Match by id, grow from the nearest ancestor, straight edges in motion; no clock, no state. Reduced motion: never ask for 0 < t < 1. */
export function sceneTransition(from: Scene, to: Scene, options?: TransitionOptions): SceneTransition;
