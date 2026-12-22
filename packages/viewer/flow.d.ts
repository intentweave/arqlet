/** Provisional (#1108): flowing edges. Pure markup helpers; the motion is a CSS animation that stops under `prefers-reduced-motion`. */
export const FLOW_DASH: '6 9';
export const FLOW_SPEED: 24;
/** No flow is faster than this (units per second). */
export const FLOW_SPEED_MAX: 60;
export const FLOW_CLASS: 'lw-flow';
/** The CSS rules of the animation (keyframes, the class, and the `prefers-reduced-motion` stop). */
export const FLOW_CSS: string;
/** The length of one repeat of a dash pattern. */
export function dashPeriod(dash: string): number;
/** The speed for an edge of `weight`, capped at `FLOW_SPEED_MAX`. */
export function flowSpeed(weight?: number, speed?: number): number;
/** `{class, 'stroke-dasharray', style}` for a line drawn from source to target; `{}` when the dash pattern has no length. */
export function flowAttributes(options?: {weight?: number; speed?: number; dash?: string}): {class?: string; 'stroke-dasharray'?: string; style?: string};
