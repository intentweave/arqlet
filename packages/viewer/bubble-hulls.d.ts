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
  /** How far the hull keeps from the boxes of other groups: its field is 0 nearer than this (default 30: the margin and two samples). */
  clearance?: number;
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
/** Whether two closed polygons overlap (an edge crosses an edge, or one lies inside the other). */
export function polygonsOverlap(a: HullPoint[], b: HullPoint[]): boolean;
/** The pairs of hull ids of groups with no member in common whose outlines overlap; empty for the result of `bubbleHulls` bar a neck with no other way. */
export function hullOverlaps(hulls: Hull[], groups: HullGroup[]): [string, string][];
export interface HullTitle {id: string; width: number; height: number}
export interface HullTitlePlace {id: string; x: number; y: number; width: number; height: number; free: boolean}
/**
 * A box for the title of every hull in free space at the top of its own outline: wholly inside it, clear of the boxes, of earlier titles and of the
 * outlines of nested groups. `titles` in the order of the placing (the outer group first). `free` is false when no free place exists.
 */
export function titlePlacements(input: {hulls: Hull[]; groups: HullGroup[]; boxes: HullBox[]; titles: HullTitle[]; step?: number; pad?: number}): HullTitlePlace[];
