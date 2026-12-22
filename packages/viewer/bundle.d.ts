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
/** The cubic Bezier segment split at `t`: the part before and the part after. */
export function splitCubic(segment: Segment, t: number): [Segment, Segment];
/**
 * The chain of segments cut where it first leaves the disc (centre `cs`, radius `rs`) and where it last enters the disc (`ct`, `rt`). An end that
 * never leaves (or enters) its disc is kept as it is; `from` and `to` tell which ends were cut.
 */
export function trimSegments(segments: Segment[], cs: Point, rs: number, ct: Point, rt: number): {segments: Segment[]; from: boolean; to: boolean};
type Tree = {x: ArrayLike<number>; y: ArrayLike<number>; parent: ArrayLike<number>; r?: ArrayLike<number>};
/**
 * The bundled path of one edge; `beta` 0 is a straight line. With `trim` (default true, needs `r`) it starts and ends on the boundaries of the source and
 * the target disc, else at their centres. `offset` moves every control point (the two strands of a pair with edges both ways go to opposite sides).
 */
export function bundlePath(overview: Tree, s: number, t: number, beta?: number, options?: {trim?: boolean; offset?: Point | null}): {path: string; segments: Segment[]; controls: Point[]; trimmed: boolean};
/**
 * One bundled path per edge (not for an edge of a disc to itself), source to target. A pair with edges both ways has one strand per direction, offset to
 * opposite sides of the pair's chord by `max(0.12 * smaller radius, separation)` (`bothWays`). `trimmed`: both ends were cut at the discs' boundaries.
 */
export function bundleEdges(overview: Tree & {edges: ArrayLike<number>; edgeWeight?: ArrayLike<number>}, options?: {beta?: number; trim?: boolean; separation?: number}):
  {edge: number; source: number; target: number; weight: number; path: string; trimmed: boolean; bothWays: boolean}[];
