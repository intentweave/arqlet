// What the cluster overview's panel asks of the engine besides the grouping, and what it reads back (provisional): the shape of the
// leaves (ADR 0034 section 14: discs, boxes, boxes with ports) and the second partition that colours the nodes (section 17).
// Pure functions, so that the request fields and the legend are tested without a page (`overview-appearance.test.mjs`).
import {valueColour} from '@arqlet/viewer/overview.js';

/** The leaf shapes of the panel, as the engine's `leafShape` takes them. */
export const LEAF_SHAPES = ['disc', 'box', 'ports'];

/** The options the panel's `nodeRadius` belongs to: only discs take it (a box gives the radius itself, the engine refuses both). */
export function layoutOptionsFor(options, shape) {
  if (shape === 'disc' || !shape) return options;
  const {nodeRadius: _radius, ...rest} = options;
  return rest;
}

/** The request field of a leaf shape: nothing for discs (the default, omitted), else `leafShape`. */
export function leafShapeRequest(shape) {
  return shape && shape !== 'disc' ? {leafShape: shape} : {};
}

/**
 * The `options.colorBy` of a panel choice, or null for none. Choices: `kind`, `top` (the top-level container: depth 0 of the
 * containment, or the dimension `top` of the leaves-only graph a flat grouping runs on), `depth:<k>` (the ancestor at depth k).
 */
export function colorByOption(choice, flat = false, dimension = 'top') {
  if (!choice) return null;
  if (choice === 'top') return flat ? `dimension:${dimension}` : 'depth:0';
  if (flat && choice.startsWith('depth:')) return null;
  return choice;
}

/** The legend of an answer's `colors`: one entry per value (in the answer's order), with its colour; null without `colors`. */
export function legendOf(overview) {
  const c = overview?.colors;
  if (!c) return null;
  const counts = new Array(c.values.length).fill(0);
  for (const k of c.color) if (k >= 0) counts[k]++;
  return c.values.map((value, k) => ({value, colour: valueColour(k), nodes: counts[k]}));
}

/** The css colour of a legend entry. */
export const cssColour = ([r, g, b]) => `rgb(${[r, g, b].map(v => Math.round(v * 255)).join(',')})`;

/** The value and the purity (share in 0..1) of cluster `i` in the answer's second partition, or null. */
export function partitionOf(overview, i) {
  const c = overview?.colors, p = overview?.purity;
  if (!c || !p || !(p.share[i] >= 0)) return null;
  return {value: c.color[i] >= 0 ? c.values[c.color[i]] : null, share: p.share[i], source: p.source};
}

/** The text a cluster's tooltip adds for the partition: `kind: symbol (93 %)`, or ''. */
export function partitionText(overview, i) {
  const x = partitionOf(overview, i);
  return x ? `${x.source}: ${x.value ?? 'none'} (${Math.round(x.share * 100)} % pure)` : '';
}
