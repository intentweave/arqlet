// The transition between two beats of one section (ADR 0047, section 9.8, item 3): which pair of beats the page is between and how
// far, as a pure function of the scroll position. The caller draws `sceneTransition(from, to).at(t)` for it. No clock, no state: the
// same position gives the same `t`, so scrolling back plays it in reverse. Provisional.
import {ease} from './scroll.js';

/**
 * The part of a beat during which the drawing stays at rest: the transition runs over the rest of the beat, so a caption (read at the middle of its beat)
 * sits beside a complete drawing (ADR 0047 9.8, item 3). The camera of scroll.js starts moving earlier (its own hold of 0.35); each is a function of the position.
 */
export const HOLD = 0.6;

/**
 * Where the page is in a transition. `position` = beat + progress, `settled` = the beat the page has settled on (its drawing is the one
 * at rest), `last` = the index of the last beat, `reduced` = prefers-reduced-motion. Returns `{from, to, t}` (beats `from` -> `to = from + 1`,
 * `t` in (0, 1) eased, or exactly 0 or 1 while the settled beat has not caught up with the position) or null when the drawing at rest is
 * the right one. With reduced motion it is always null: there is no value of `t` between the two scenes, only the beat's switch.
 */
export function glideAt(position, settled, {last, reduced = false, hold = HOLD}) {
  if (reduced || settled === null || settled === undefined || last < 1) return null;
  const j = Math.min(last - 1, Math.max(0, Math.floor(position)));
  const raw = (position - j - hold) / (1 - hold);
  const t = ease(Math.min(1, Math.max(0, raw)));
  // The pair the settled beat belongs to: (j, j+1) while it is one of the two; one beat behind the position (the position has just
  // crossed into the next beat: the end of the previous pair, until the beat settles); or one beat ahead (just crossed back).
  if (settled === j || settled === j + 1) {
    if (t === 0 && settled === j) return null;
    if (t === 1 && settled === j + 1) return null;
    return {from: j, to: j + 1, t};
  }
  if (settled === j - 1) return {from: j - 1, to: j, t: 1};
  if (settled === j + 2) return {from: j + 1, to: j + 2, t: 0};
  return null;
}

/** `{from, to}` pairs of the beats of a step that can glide: two scenes (or two scopes) that differ and no overview switch between them and neither marked `noGlide` (two unrelated scenes, as a peek and the view). */
export function glidePairs(beats) {
  const kind = show => show.scene !== undefined ? 'scene' : show.scope !== undefined ? 'scope' : null;
  const index = show => show.scene ?? show.scope;
  const pairs = [];
  for (let k = 0; k + 1 < beats.length; k++) {
    const a = beats[k].show, b = beats[k + 1].show;
    if (kind(a) && kind(a) === kind(b) && index(a) !== index(b) && !beats[k].switch && !beats[k].noGlide && !beats[k + 1].noGlide) pairs.push(k);
  }
  return pairs;
}
