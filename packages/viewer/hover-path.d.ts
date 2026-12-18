import type {Scene} from '@arqlet/contracts';

/** Provisional (#984). Where an element lies on the path: `up` (before the origin, against the logical direction), `down` (after it), both at the same hop, or the origin. */
export type PathDirection = 'origin' | 'up' | 'down' | 'both';
export interface PathHop {hop: number; direction: PathDirection}

export interface HoverPath {
  origin: {nodeId: string} | {edgeId: string};
  depth: number;
  /** Nodes (and bus lines) on the path with their shortest hop; each once. */
  nodes: Map<string, PathHop>;
  /** Routes on the path with their hop (a route has the hop of the node it leads to; a route as origin has 0). */
  routes: Map<string, PathHop>;
  /** The ids at the last hop (`depth`). */
  limit: {nodes: string[]; routes: string[]};
  /** Where the path goes on past the limit: nodes, and routes with the end where it goes on. */
  continues: {nodes: Set<string>; routes: Map<string, 'source' | 'target' | 'both'>};
}

/**
 * The path through a node (`{nodeId}`) or route (`{edgeId}`) of a scene, up to `depth` hops (default 4) before and after
 * it, from the scene alone. A scene is read as immutable (its index is cached per scene object). `null` for an unknown element.
 */
export function hoverPath(scene: Scene, target: {nodeId: string} | {edgeId: string} | null, options?: {depth?: number}): HoverPath | null;

export interface FoldedPath {
  /** Shown boxes and routes the engine's answer says carry the path. */
  nodes: Set<string>;
  routes: Set<string>;
  /** Shown (collapsed) boxes that hold nodes of the path inside them, with how many. */
  folded: Map<string, number>;
}

/** Stage 2: lays the engine's `neighbourhood` or `trace` answer over the scene. `parentOf` gives the parent of a source-graph node. */
export function foldedPath(scene: Scene, answer: {nodes?: string[]; visible?: {nodes: string[]; routes: string[]}}, parentOf: (id: string) => string | null | undefined): FoldedPath;

/**
 * Draws a path over an SVG that `renderSvg` made from `scene`: classes and marker elements only. Returns the function that removes it.
 */
export function markHoverPath(host: SVGSVGElement, scene: Scene, path: HoverPath | FoldedPath, options?: {colour?: string; inject?: boolean; document?: Document}): () => void;

/** The style rules `markHoverPath` needs, for a page whose content security policy forbids the style element it would add (then pass `inject: false`). */
export const HOVER_PATH_CSS: string;
