// Provisional (#1152). The shapes of the ends of a route, shared by renderSvg and the GPU buffers.
import type {ArrowShape} from './style.js';

export const ARROW_SHAPES: readonly ArrowShape[];
/** The size of a head in world units. */
export const HEAD_SIZE: number;
export const HEAD_STROKE: number;
/** `null` for `'none'`, a known shape as it is, anything else the default `'triangle'`. */
export function arrowShapeOf(name: unknown): Exclude<ArrowShape, 'none'> | null;
/** How much of the route's end a head hides, in world units (0 for filled heads and the open arrow). */
export function trimOf(name: ArrowShape | null | undefined): number;
/** `points` shortened by `start` and `end` world units at the first and last point (an end whose last segment is shorter is left). */
export function trimPoints<P extends {x: number; y: number}>(points: P[], start: number, end: number): P[];
/** Whether the cut of a head applies at the end of `points` (its last segment is longer than the cut). */
export function trimFits(points: {x: number; y: number}[], name: ArrowShape, atStart?: boolean): boolean;
/** The triangles (three corners each) of a head whose tip lies at `end`, for a route arriving in direction (dx, dy). */
export function headTriangles(name: ArrowShape, end: {x: number; y: number}, dx: number, dy: number): [number, number][][];
