/** Provisional (#1007): the node kinds the `stateMachine` preset styles. */
export const STATE_MACHINE_KINDS: Readonly<Record<'state' | 'region' | 'initial' | 'final' | 'decision' | 'merge' | 'fork' | 'join' | 'history' | 'deepHistory', string>>;
/** Provisional (#1007): the shape fields and the size of a pseudostate kind (a diamond is a `polygon` with its `points`, a fork or join a bar), `null` for another kind. */
export function pseudostate(kind: string, options?: {direction?: string}): {shape: 'circle' | 'polygon' | 'rect'; points?: [number, number][]; size: {width: number; height: number}} | null;
/** Provisional (#1007): `trigger [guard] / effect`, each part when given. */
export function transitionLabel(t?: {trigger?: string; guard?: string; effect?: string}): string;
export interface TextSize { width: number; height: number }
/** Provisional (#1007): the `entry`, `do` and `exit` actions of a state as rows `entry / action`, in that order (the compartments only; `stateMachineOptions` prepends the state's name as a `title` row). */
export function stateRows(actions?: {entry?: string | string[]; do?: string | string[]; exit?: string | string[]}, measure?: (text: string) => TextSize): {id: string; label: string; compartment: string; width: number; height: number}[];
export interface StateMachineModel {
  states?: Record<string, {entry?: string | string[]; do?: string | string[]; exit?: string | string[]}>;
  transitions?: Record<string, {trigger?: string; guard?: string; effect?: string}>;
}
/** Provisional (#1007): the layout options of a state machine (sizes, rows, labels, `swimlanes` over `region` containers, `markBackEdges`), derived from the graph and its model; the graph is not changed. */
export function stateMachineOptions(
  graph: {defaultDirection?: string; nodes: {id: string; kind: string; label: string; parentId?: string | null}[]; edges: {id: string}[]},
  model?: StateMachineModel,
  options?: {measure?: (text: string) => TextSize; direction?: string},
): Record<string, unknown>;
