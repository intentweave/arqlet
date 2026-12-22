/** Provisional (#1107). A box in the drawing's coordinates. */
export interface HullBox {id: string; x: number; y: number; width: number; height: number}
export interface HullPoint {x: number; y: number}
export interface HullGroup {id: string; members: string[]}
/** An edge between two boxes: its route (the polyline of the engine), or, without points, the line between the box centres. */
export interface HullGuide {source: string; target: string; points?: HullPoint[]}
export interface HullOptions {
  /** Distance between the samples of the grid (default 8). */
  cell?: number;
  /** How far the core of the hull grows around a member before the soft edge (default 14). */
  margin?: number;
  /** Width of the soft edge; the outline lies about half of it outside the core (default 60). */
  reach?: number;
  /** Width of the core of a neck (default 8). */
  neck?: number;
  /** Radius of the blur of the distance field, which rounds the outline; 0 for none (default 24). */
  blur?: number;
  /** Rounds of corner cutting of the outline (default 2). */
  smooth?: number;
}
export interface Hull {
  id: string;
  /** The closed outline (a polygon, not repeating its first point); empty for a group without boxes. */
  outline: HullPoint[];
  /** Polygons cut out of the outline (a non-member surrounded by the group). */
  holes: HullPoint[][];
  /** SVG path data of the outline and the holes; draw with `fill-rule="evenodd"`. */
  path: string;
  members: number;
  /** Members whose box is not wholly inside the outline: empty. */
  outside: string[];
  /** Boxes of other groups whose centre is inside the hull: avoided, minimised, not always zero. */
  nonMembers: string[];
  /** Number of joins made between pieces of the group. */
  necks: number;
  /** Whether the corner cutting was kept (it is dropped if it would leave a member's box outside). */
  smoothed: boolean;
}
export const DEFAULTS: Required<HullOptions>;
/** One soft hull per group, in the groups' order. Pure and deterministic. */
export function bubbleHulls(input: {boxes: HullBox[]; groups: HullGroup[]; guides?: HullGuide[]; options?: HullOptions}): Hull[];
export function pointInPolygon(p: HullPoint, poly: HullPoint[]): boolean;
/** Signed area (positive when the points run clockwise on screen). */
export function polygonArea(poly: HullPoint[]): number;
export function hullPath(polygons: HullPoint[][]): string;
