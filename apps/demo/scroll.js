// The scroll controller and the SVG camera of the demo page (ADR 0047, sections 9.2 and 9.3). Provisional.
//
// Position is the state. A section has beats (caption blocks); the position of the page in a section is a number `beat + progress`
// (progress 0 to 1 inside the beat). Everything here is pure (no DOM, no clock of its own) except `createScrollController`, which
// reads the DOM once per animation frame while a section is on screen and never calls the engine itself: it reports settled beats.
//   - `positionOf(rects, line)`: the position from the caption rectangles and a horizontal line of the viewport.
//   - `createBeatTracker({dwellMs, hysteresis})`: which beat is current; a beat settles after it has held for the dwell, and a boundary
//     is crossed only by more than the hysteresis (a fraction of a beat), so a fast scroll runs nothing and a boundary does not flicker.
//   - the camera: `boundsOf`, `fitAspect`, `cameraAt` (keyframes per beat, eased between them, a jump with reduced motion), `viewBoxOf`.
// The values (dwell 150 ms, hysteresis 10 %) are parameters to be tuned on the built page; none of them is measured.

export const DWELL_MS = 150;
export const HYSTERESIS = 0.1;
export const CAMERA_EPSILON = 0.001;

/** The position `beat + progress` of `line` (a y in viewport pixels) over caption rectangles `{top, bottom}` in order, clamped to the first and last beat. */
export function positionOf(rects, line) {
  if (!rects.length) return 0;
  if (line <= rects[0].top) return 0;
  const last = rects.length - 1;
  if (line >= rects[last].bottom) return last + 0.999999;
  for (let i = 0; i <= last; i++) {
    const r = rects[i];
    // The gap between two captions belongs to the earlier beat, at its end.
    const end = i < last ? rects[i + 1].top : r.bottom;
    if (line < end) return i + Math.min(0.999999, Math.max(0, (line - r.top) / Math.max(1, r.bottom - r.top)));
  }
  return last;
}

/**
 * Which beat is current. `update(position, now)` returns `{beat, settled}`: `beat` is the beat the page is at (with hysteresis),
 * `settled` is the beat that has held for `dwellMs` (or null until one has), and it changes only when `beat` has been the same for the dwell.
 * `onSettle(beat, previous)` is called once for each settling. With `dwellMs: 0` a beat settles at once (reduced motion: the captions entering decide).
 */
export function createBeatTracker({dwellMs = DWELL_MS, hysteresis = HYSTERESIS, onSettle} = {}) {
  let beat = null;
  let since = 0;
  let settled = null;
  return {
    update(position, now, dwell = dwellMs) {
      const nearest = Math.floor(position);
      if (beat === null) { beat = nearest; since = now; }
      // Stay on the current beat while the position is within the hysteresis of its span.
      else if (position < beat - hysteresis || position >= beat + 1 + hysteresis) { beat = nearest; since = now; }
      if (settled !== beat && now - since >= dwell) {
        const previous = settled;
        settled = beat;
        onSettle?.(settled, previous);
      }
      return {beat, settled};
    },
    get beat() { return beat; },
    get settled() { return settled; },
    reset() { beat = null; settled = null; since = 0; },
  };
}

// --- The camera: a viewBox, a pure function of the position --------------------------------------------------------------

/** The box `{x, y, width, height}` around rectangles `{x, y, width, height}`, grown by `margin` (a fraction of the larger side, at least `min`). */
export function boundsOf(rects, margin = 0.08, min = 20) {
  if (!rects.length) return null;
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const r of rects) { x0 = Math.min(x0, r.x); y0 = Math.min(y0, r.y); x1 = Math.max(x1, r.x + r.width); y1 = Math.max(y1, r.y + r.height); }
  const pad = Math.max(min, Math.max(x1 - x0, y1 - y0) * margin);
  return {x: x0 - pad, y: y0 - pad, width: x1 - x0 + 2 * pad, height: y1 - y0 + 2 * pad};
}

/** The box widened (never narrowed) to the aspect ratio `aspect` = width / height of the stage, around its centre. */
export function fitAspect(box, aspect) {
  const cx = box.x + box.width / 2, cy = box.y + box.height / 2;
  let {width, height} = box;
  if (width / height < aspect) width = height * aspect; else height = width / aspect;
  return {x: cx - width / 2, y: cy - height / 2, width, height};
}

export const ease = t => t * t * (3 - 2 * t);

const lerp = (a, b, t) => a + (b - a) * t;
export const lerpBox = (a, b, t) => ({x: lerp(a.x, b.x, t), y: lerp(a.y, b.y, t), width: lerp(a.width, b.width, t), height: lerp(a.height, b.height, t)});

/**
 * The camera at `position` for `keyframes` (one box per beat). Inside a beat the camera stays on its keyframe for the first part of the
 * beat and moves to the next keyframe over the rest (`hold` is the fraction that stays), eased; the last beat holds. With `reduced` motion
 * the camera is always the keyframe of the beat: no value in between.
 */
export function cameraAt(keyframes, position, {reduced = false, hold = 0.35} = {}) {
  const last = keyframes.length - 1;
  const beat = Math.min(last, Math.max(0, Math.floor(position)));
  if (reduced || beat === last) return keyframes[beat];
  const progress = position - beat;
  if (progress <= hold) return keyframes[beat];
  return lerpBox(keyframes[beat], keyframes[beat + 1], ease((progress - hold) / (1 - hold)));
}

export const viewBoxOf = box => `${round(box.x)} ${round(box.y)} ${round(box.width)} ${round(box.height)}`;
const round = n => Math.round(n * 100) / 100;

/** True when two boxes differ by more than `eps` of the first one's size (the camera is applied only then). */
export function cameraMoved(a, b, eps = CAMERA_EPSILON) {
  if (!a || !b) return a !== b;
  const s = Math.max(a.width, a.height) || 1;
  return ['x', 'y', 'width', 'height'].some(k => Math.abs(a[k] - b[k]) > eps * s);
}

// --- The DOM side ---------------------------------------------------------------------------------------------------------

/**
 * Watches the sections. `sections` is `[{id, element, beats: [captionElement], onBeat(beat, previous), onPosition(position)}]`.
 * A scroll event sets a flag; one animation-frame loop runs only while a section intersects the viewport and, per section on screen,
 * computes the position, feeds its tracker and, when the position changed, calls `onPosition` (the camera). `onBeat` is the settled beat.
 * `onNear(id, near)` is told when a section comes within one screen (prefetch) and when it is two screens away (release).
 * Returns `{stop(), position(id), jump(id, beat)}`.
 */
export function createScrollController({sections, window: win = globalThis.window, reducedMotion = () => false, line = 0.5, onNear}) {
  const doc = win.document;
  const state = new Map(sections.map(s => [s.id, {
    ...s, visible: false, near: false, far: true, position: null,
    tracker: createBeatTracker({onSettle: (b, p) => s.onBeat?.(b, p)}),
  }]));
  let dirty = true, frame = 0, stopped = false;
  const mark = () => { dirty = true; if (!frame && !stopped) frame = win.requestAnimationFrame(tick); };
  const rectsOf = s => s.beats.map(e => { const r = e.getBoundingClientRect(); return {top: r.top, bottom: r.bottom}; });
  function tick(now) {
    frame = 0;
    if (!dirty) return;
    dirty = false;
    let pending = false;
    const height = win.innerHeight;
    for (const s of state.values()) {
      const r = s.element.getBoundingClientRect();
      const visible = r.bottom > 0 && r.top < height;
      s.visible = visible;
      // Near: within one screen; far: more than two screens away.
      const near = r.bottom > -height && r.top < 2 * height, far = r.bottom < -2 * height || r.top > 3 * height;
      if (near && !s.near) { s.near = true; s.far = false; onNear?.(s.id, true); }
      else if (far && s.near) { s.near = false; s.far = true; onNear?.(s.id, false); }
      if (!visible) continue;
      const reduced = reducedMotion();
      let position = positionOf(rectsOf(s), height * line);
      if (reduced) position = Math.floor(position);
      s.tracker.update(position, now, reduced ? 0 : DWELL_MS);
      // A beat that has not held for the dwell yet needs another look when no scroll event comes.
      if (s.tracker.beat !== s.tracker.settled) pending = true;
      if (s.position === null || Math.abs(position - s.position) > 1e-4) { s.position = position; s.onPosition?.(position); }
    }
    if (pending) mark();
  }
  const onScroll = () => mark();
  win.addEventListener('scroll', onScroll, {passive: true});
  win.addEventListener('resize', onScroll, {passive: true});
  mark();
  return {
    stop() { stopped = true; win.removeEventListener('scroll', onScroll); win.removeEventListener('resize', onScroll); if (frame) win.cancelAnimationFrame(frame); },
    position: id => state.get(id)?.position ?? null,
    refresh: mark,
    jump(id, beat) {
      const s = state.get(id);
      const e = s?.beats[beat];
      if (e) e.scrollIntoView({block: 'center', behavior: 'auto'});
    },
  };
}
