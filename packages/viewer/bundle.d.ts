/** Provisional (#1109): hierarchical edge bundling for an overview answer. Pure geometry; the page draws the paths. */
export interface Point { x: number; y: number }
export type Segment = [Point, Point, Point, Point];
/** The default bundling strength. */
export const DEFAULT_BETA: 0.85;
/** The centres on the tree path from disc `s` up to the lowest common ancestor and down to disc `t` (through a virtual root for two roots). */
export function treePath(overview: {x: ArrayLike<number>; y: ArrayLike<number>; parent: ArrayLike<number>}, s: number, t: number): Point[];
/** The polygon pulled towards the chord between its ends by `1 - beta` (clamped to [0, 1]). */
export function straighten(points: Point[], beta: number): Point[];
/** The cubic Bezier segments of the clamped uniform cubic B-spline over the points (at least two). */
export function splineSegments(points: Point[]): Segment[];
/** SVG path data of consecutive cubic Bezier segments. */
export function segmentsPath(segments: Segment[]): string;
/** The bundled path of one edge, from the centre of `s` to the centre of `t`; `beta` 0 is a straight line. */
export function bundlePath(overview: {x: ArrayLike<number>; y: ArrayLike<number>; parent: ArrayLike<number>}, s: number, t: number, beta?: number): {path: string; segments: Segment[]; controls: Point[]};
/** One bundled path per edge (not for an edge of a disc to itself), source to target. */
export function bundleEdges(overview: {x: ArrayLike<number>; y: ArrayLike<number>; parent: ArrayLike<number>; edges: ArrayLike<number>; edgeWeight?: ArrayLike<number>}, options?: {beta?: number}):
  {edge: number; source: number; target: number; weight: number; path: string}[];
