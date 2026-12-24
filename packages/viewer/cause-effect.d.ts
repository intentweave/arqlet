import type {Scene} from '@arqlet/contracts';
import type {NodeStyle, EdgeStyle} from './style.js';
import type {Finding, FindingsOverlay, FindingsOptions} from './findings.js';

/** Provisional (#1006): the node kinds the `causeEffect` preset styles. */
export const CAUSE_EFFECT_KINDS: Readonly<{cause: 'cause'; gate: 'gate'; effect: 'effect'}>;
/** Provisional (#1006): the `layerHints` option (causes `first`, effects `last`) for the cause and effect nodes of a graph; with `orderBy` a field name, also `orderHints` that put the causes, and the effects, in the order of that field. */
export function causeEffectOptions(graph: {nodes: {id: string; kind: string; properties?: Record<string, unknown>}[]}, options?: {orderBy?: string}): {layerHints: Record<string, 'first' | 'last'>; orderHints?: Record<string, {after: string | null}>};
/** Provisional (#1006): looks for the kinds `gap` and `path`, for `findingsOverlay`'s `looks`. */
export const CAUSE_EFFECT_LOOKS: Readonly<Record<'gap' | 'path', Readonly<NodeStyle & EdgeStyle>>>;

/** E exclusive, I at least one, O exactly one, R requires (between causes); M masks (between effects). */
export interface Constraint { id: string; type: 'E' | 'I' | 'O' | 'R' | 'M'; members: string[]; text?: string }
/** Provisional (#1006): constraint brackets as dashed routes of kind `constraint` with labels, laid over a laid-out scene; the flow routes are the same objects. */
export function constraintEdges(scene: Scene, constraints: Constraint[]): {scene: Scene; unknown: string[]};
/** Provisional (#1006): the elements a combination lights (`column.path`), as the `path` kind of the findings overlay. */
export function combinationOverlay(scene: Scene, column: {path?: string[]} | null | undefined, options?: FindingsOptions): FindingsOverlay;

export interface DecisionTableInput {
  causes: {id: string; label?: string}[];
  effects: {id: string; label?: string}[];
  columns: {id: string; causes: Record<string, boolean | null>; effects: Record<string, boolean | 'both' | null>; path?: string[]}[];
}
export interface DecisionTableModel {
  rows: {id: string; label: string; group: 'cause' | 'effect'; kinds: string[]}[];
  columns: {id: string; kinds: string[]; text?: string; path: string[]}[];
  cells: {text: string; value: boolean | 'both' | null; kinds: string[]}[][];
}
/** Provisional (#1006): the table as data; gaps and conflicts come from `findings` (elements: column ids, row ids, `column/row`), nothing is evaluated. */
export function decisionTable(table: DecisionTableInput, findings?: Finding[]): DecisionTableModel;
export interface DecisionTableHandle { highlight(lit?: {row?: string; column?: string}): void }
/** Provisional (#1006): draws the model as a table; headers call `onHover({column})` or `{row}`, and `null` on leaving. */
export function renderDecisionTable(host: {replaceChildren(...n: unknown[]): void}, model: DecisionTableModel, options?: {document?: unknown; onHover?: (h: {column: string} | {row: string} | null) => void}): DecisionTableHandle;

/** Provisional (#1006): an `onHover` for `renderDecisionTable` that lights the hovered column's path (or the hovered row's node) in `scene` through `show(overlay)`, and calls `show(null)` on leaving. */
export function hoverCoupling(scene: Scene, model: DecisionTableModel, show: (overlay: FindingsOverlay | null) => void, options?: FindingsOptions): (hover: {column?: string; row?: string} | null) => void;
