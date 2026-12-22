// The pure parts of the force section (force.js): the constants of its clock, the fixed scatter, and the geometry of its lines. No DOM, so a test can import it. Provisional.

/** Steps asked for per animation frame (the engine takes at most 14 a call), and for one call when nothing is drawn in between. */
export const STEPS_PER_FRAME = 3, STEPS_PER_CALL = 14;
/** What dragging holds the simulation at (d3's alphaTarget while a node is dragged), and the distance of one arrow key press (layout units). */
export const DRAG_ALPHA = 0.3, KEY_STEP = 40;
/** A fixed pseudo-random sequence in [0, 1) (mulberry32): the same scatter on every visit. */
export function sequence(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6D2B79F5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** The point `at` (a box centre) clamped into `area` = {x, y, width, height}, with room `m` for the box. */
export const clampInto = (at, area, mx = 0, my = 0) => ({
  x: Math.min(area.x + area.width - mx, Math.max(area.x + mx, at.x)),
  y: Math.min(area.y + area.height - my, Math.max(area.y + my, at.y)),
});

/** The end of the segment from the centre `from` to the centre `to`, where it leaves the box of `to` ({w, h} half sizes) plus `gap`. */
export function clipToBox(from, to, half, gap = 3) {
  const dx = from.x - to.x, dy = from.y - to.y;
  if (dx === 0 && dy === 0) return {...to};
  const t = Math.min(dx !== 0 ? (half.w + gap) / Math.abs(dx) : Infinity, dy !== 0 ? (half.h + gap) / Math.abs(dy) : Infinity);
  return t >= 1 ? {...to} : {x: to.x + dx * t, y: to.y + dy * t};
}

