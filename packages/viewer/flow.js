// Provisional (#1108): flowing edges, an animated direction without arrowheads. A dashed line whose dashes move along the route from its
// first point to its last (the source to the target). The markup is a class, a dash pattern and an animation duration; the motion is a CSS
// animation (`FLOW_CSS`), which stops under `prefers-reduced-motion`, so the page must carry the rules (renderSvg embeds them when the flow is
// on; a page under a strict content security policy copies them into its own style sheet). Pure; no DOM.
//
// The math: the dash pattern repeats every `period` units; moving the pattern by one period per cycle makes the dashes move at
// `period / duration` units per second, so the duration is `period / speed` for a wanted speed. The speed is capped at `FLOW_SPEED_MAX`.

/** The default dash pattern: 6 on, 9 off (period 15). */
export const FLOW_DASH = '6 9';
/** The default speed in units per second. */
export const FLOW_SPEED = 24;
/** No flow is faster than this (units per second), whatever the weight asks for. */
export const FLOW_SPEED_MAX = 60;
/** The class of a flowing line. */
export const FLOW_CLASS = 'lw-flow';

/** The rules of the animation; under `prefers-reduced-motion: reduce` nothing moves and the dashes stand still. */
export const FLOW_CSS = `.${FLOW_CLASS}{animation:lw-flow var(--lw-flow-duration,1s) linear infinite}@keyframes lw-flow{to{stroke-dashoffset:calc(-1 * var(--lw-flow-period,15))}}@media (prefers-reduced-motion:reduce){.${FLOW_CLASS}{animation:none}}`;

/** The length of one repeat of a dash pattern (`'6 9'` is 15; an odd list repeats once more, as in SVG). */
export function dashPeriod(dash) {
  const parts = String(dash).split(/[\s,]+/).map(Number).filter(v => Number.isFinite(v) && v >= 0);
  if (!parts.length) return 0;
  const sum = parts.reduce((a, b) => a + b, 0);
  return (parts.length % 2 ? 2 : 1) * sum;
}

/** The speed for an edge of `weight` (at least 1): a base speed that grows with the logarithm of the weight, capped at `FLOW_SPEED_MAX`. */
export function flowSpeed(weight = 1, speed = FLOW_SPEED) {
  const w = Number.isFinite(weight) && weight > 1 ? weight : 1;
  const base = Number.isFinite(speed) && speed > 0 ? speed : FLOW_SPEED;
  return Math.min(FLOW_SPEED_MAX, base * (1 + 0.25 * Math.log2(w)));
}

/**
 * The attributes of a flowing line: `{class, 'stroke-dasharray', style}`. `weight` raises the speed (capped), `speed` is the base speed,
 * `dash` the pattern. The line must be drawn from the source to the target for the dashes to move that way. A pattern without a
 * length gives no flow (an empty object).
 */
export function flowAttributes({weight = 1, speed = FLOW_SPEED, dash = FLOW_DASH} = {}) {
  const period = dashPeriod(dash);
  if (!(period > 0)) return {};
  const duration = Math.round(period / flowSpeed(weight, speed) * 1000) / 1000;
  return {class: FLOW_CLASS, 'stroke-dasharray': dash, style: `--lw-flow-duration:${duration}s;--lw-flow-period:${period}`};
}
