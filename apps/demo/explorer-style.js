// The appearance of the explorer's scenes: sheets for @arqlet/viewer's renderSvg whose colours are CSS variables (defined in
// demo.css for both themes), so a theme change needs no new request and no new drawing. Colours follow the node and edge kinds of
// the dataset. Provisional (ADR 0047).
import {STYLE_PRESETS} from './vendor/viewer/style.js';

export const NODE_KINDS = ['person', 'institution', 'award', 'field', 'work', 'discovery'];
export const EDGE_KINDS = ['doctoral advisor', 'influenced by', 'employer', 'educated at', 'award received', 'field of work', 'notable work', 'discovered by'];
const slug = kind => kind.replace(/ /g, '-');
/** The CSS variable that colours a kind (`--k-person`, `--ks-person` for its stroke, `--e-employer` for an edge kind). */
export const nodeFill = kind => `var(--k-${slug(kind)})`;
export const nodeStroke = kind => `var(--ks-${slug(kind)})`;
export const edgeStroke = kind => `var(--e-${slug(kind)})`;
const EDGE_DASH = {'influenced by': '6 4', 'educated at': '3 3'};

/** The sheet of the network and the neighbourhood: boxes by node kind, edges by edge kind, the advisor edges drawn heavier. */
export const networkSheet = () => ({
  theme: {frameFill: 'none', frameStroke: 'var(--rule)', title: 'var(--muted)', leafFill: 'var(--canvas)', leafStroke: 'var(--control)', text: 'var(--text)',
    route: 'var(--edge)', arrow: 'var(--edge)', labelFill: 'var(--canvas)', labelText: 'var(--text)', junctionFill: 'var(--edge)', junctionStroke: 'var(--canvas)',
    selectedFill: 'var(--pressed)', selectedStroke: 'var(--accent)', hover: 'var(--focus)', crossing: 'var(--hit)', pin: 'var(--hit)'},
  rules: [
    ...NODE_KINDS.map(kind => ({selector: `node[kind=${kind}]`, style: {fill: nodeFill(kind), stroke: nodeStroke(kind), strokeWidth: kind === 'person' ? 2 : 1.5, text: 'var(--text)'}})),
    ...EDGE_KINDS.map(kind => ({selector: `edge[kind=${kind}]`, style: {stroke: edgeStroke(kind), arrow: edgeStroke(kind), width: kind === 'doctoral advisor' ? 2.5 : 1.4,
      ...(EDGE_DASH[kind] ? {dash: EDGE_DASH[kind]} : {})}})),
  ],
});

/** The metro preset of the viewer with its colours from CSS variables (as the page's first hero image drew it). */
export const metroSheet = () => {
  const metro = STYLE_PRESETS.metro;
  return {
    ...metro,
    palette: [1, 2, 3, 4, 5, 6].map(i => `var(--line-${i})`),
    theme: {...metro.theme, frameFill: 'none', frameStroke: 'var(--muted)', title: 'var(--muted)', leafFill: 'var(--canvas)', leafStroke: 'var(--text)', text: 'var(--text)',
      route: 'var(--muted)', arrow: 'var(--muted)', labelFill: 'var(--canvas)', labelText: 'var(--text)', junctionFill: 'var(--canvas)', junctionStroke: 'var(--text)'},
    rules: metro.rules.map(r => ({...r, style: Object.fromEntries(Object.entries(r.style).map(([k, v]) => [k, v === '#ffffff' ? 'var(--canvas)' : v === '#1b1b1b' ? 'var(--text)' : v]))})),
  };
};

/** The metro preset for a drawing without buses (provisional): thick coloured lines by edge kind with arrowheads, the boxes with a heavier outline. */
export const metroLinksSheet = () => {
  const base = metroSheet();
  const kinds = {data: 'var(--line-2)', call: 'var(--line-1)', event: 'var(--line-5)'};
  return {...base, rules: [...base.rules,
    ...Object.entries(kinds).map(([kind, colour]) => ({selector: `edge[kind=${kind}]`, style: {stroke: colour, arrow: colour, width: 5, opacity: 1}})),
    {selector: 'leaf', style: {strokeWidth: 3}}]};
};
