import type {Graph} from '@arqlet/contracts';

export type {Graph} from '@arqlet/contracts';

/**
 * Provisional (ADR 0021): openCypher queries over an Arqlet graph, in a WebAssembly module without the layout engine.
 * Calls are synchronous; a host that queries large graphs runs them in a worker.
 */

/** URL of the module shipped with this package (`arqlet-query.wasm` beside this module). */
export const defaultWasmUrl: URL;

/** A value a query sees or takes: a JSON value; an object is a map. */
export type PropertyValue = null | boolean | number | string | PropertyValue[] | {[key: string]: PropertyValue};

/**
 * Properties beside the graph, by node id and by edge id. The keys `id`, `kind`, `label`, `parentId` and `weight` are
 * refused: they name properties of the graph itself.
 */
export interface Payload {
  nodes?: {[nodeId: string]: {[key: string]: PropertyValue}};
  edges?: {[edgeId: string]: {[key: string]: PropertyValue}};
}

export interface QueryInit {
  /** The values of the `$name` parameters. */
  params?: {[name: string]: PropertyValue};
  /** Execution limits: steps of work (default 20 000 000), rows held (2 000 000), hops of an unbounded `*` (64). */
  maxSteps?: number;
  maxRows?: number;
  maxHops?: number;
  /**
   * Provisional (#351): what happens when the work budget (`maxSteps`) or the rows limit (`maxRows`) runs out in an
   * expansion (a variable-length or a one-hop step) of the main pipeline. `'error'` (the default) is the limit error.
   * `'answer'` answers with the rows that step had found (breadth first where the query allows it: the nearest end nodes
   * first) and `truncated: true`; the operations after it run on them within one further allowance, so that the budget of
   * the whole query is three times `maxSteps` (a second expansion that runs out after the cut, a budget that runs out in
   * another operation or inside an `EXISTS`, and the hop limit are errors). A count or a list is of what was found. When
   * the operations after the expansion run out of budget (a sort, `DISTINCT`, an aggregation; #406), the answer is the rest
   * of the query over the longest prefix of the expansion's rows that fits (`truncated: true`), or, if that is every row of
   * a whole expansion, the complete answer with `exceededBudget: true`. A larger budget never gives fewer rows. The same
   * budget gives the same answer.
   */
  overBudget?: 'error' | 'answer';
  /** Provisional (#411): the query runs and the answer carries `plan` (see {@link QueryAnswer}). */
  plan?: boolean;
  /** Provisional (#411): the plan only, nothing runs; the same as starting the query with `EXPLAIN`. */
  explain?: boolean;
  /**
   * Provisional (#1185): the answer also carries `mermaid`, a flowchart of the nodes, relationships and paths in the rows
   * (see {@link MermaidText}). Rows that hold values only are an error.
   */
  format?: 'mermaid';
  /** With `format`: the most boxes (default 50, 1 to 500). */
  maxNodes?: number;
  /** With `format`: the most characters (code points) of the text (default 8 000, 200 to 50 000). */
  maxChars?: number;
}

/**
 * Provisional (#1185): the flowchart of an answer. Labels and ids come from the data and are escaped as Mermaid entity codes
 * (`#34;`). A host that renders the text keeps Mermaid's `securityLevel: 'strict'` (its default).
 */
export interface MermaidText {
  text: string;
  /** The node id of each Mermaid id (`n1`, `n2`, ...; they hold for this answer only). */
  nodes: {[mermaidId: string]: string};
  /** The edge ids of the drawn relationships, in the order of their lines. */
  edges: string[];
  shown: {nodes: number; edges: number};
  total: {nodes: number; edges: number};
  /** Only when something was left out: by which bounds (`maxEdges` is fixed at 500). The text says it too. */
  cut?: ('maxChars' | 'maxEdges' | 'maxNodes')[];
}

/**
 * A value in a row of an answer: a JSON value or a list. Every object is tagged: a node is `{node: id}`, an edge
 * `{edge: id}`, a map `{map: {key: value}}`, a path (`shortestPath`, `allShortestPaths`, `p = …`; provisional, #427)
 * `{path: {nodes: [{node: id}, …], relationships: [{edge: id}, …]}}` with one node more than relationships, in the order
 * the pattern is written.
 */
export type QueryValue =
  | null
  | boolean
  | number
  | string
  | {node: string}
  | {edge: string}
  | {map: {[key: string]: QueryValue}}
  | {path: {nodes: {node: string}[]; relationships: {edge: string}[]}}
  | QueryValue[];

export interface LoadAnswer {
  /** The nodes and edges of the graph as given. */
  nodes: number;
  edges: number;
  /** The edges a query does not see: no target, or an end that is no node. */
  unresolvedEdges: number;
}

export interface QueryAnswer {
  columns: string[];
  rows: QueryValue[][];
  rowCount: number;
  /** The ids of the nodes and edges in the rows, once each, in the order they first appear. */
  nodes: string[];
  edges: string[];
  /** What the query could see (resolved edges only). */
  graph: {nodes: number; edges: number};
  /** Payload entries for ids the graph does not have (or unresolved edges), ignored by the query. */
  ignoredContent?: number;
  /**
   * Provisional (#411): with `plan: true`, `explain: true` or a query that starts with `EXPLAIN`: the plan as text, one operator
   * per line, indented by nesting, with the way each variable-length step and each seek goes and why a fast path was not
   * taken. Deterministic (the same natively and in WASM). Without them the answer has no `plan`.
   */
  plan?: string;
  /** Provisional (#411): with `plan: true`, the steps of work the run counted (deterministic; the measure `maxSteps` limits). */
  steps?: number;
  /** Provisional (#411): `true` when only the plan was asked for: nothing ran, `rows` is empty. */
  explain?: boolean;
  /** Provisional (#1185): only with `format: 'mermaid'`. */
  mermaid?: MermaidText;
  /** Only with `overBudget: 'answer'`: whether the rows are partial because the work budget ran out. */
  truncated?: boolean;
  /** Only with `overBudget: 'answer'` and only when true (#406): the rows are complete, but the query needed more than `maxSteps` (the operations after the expansion ran into the extended allowance). Never together with `truncated: true`. */
  exceededBudget?: boolean;
}

/** An error is an answer, not an exception. A query error reads `query <class>: message`. */
export type Answer<T> = ({ok: true} & T) | {ok: false; error: string};

export interface QueryEngine {
  /** Keeps `graph` and its optional payload, replacing what was loaded. A refused load keeps what was loaded. */
  load(graph: Graph, init?: {payload?: Payload}): Answer<LoadAnswer>;
  /** Runs an openCypher query (read only) over the loaded graph. */
  query(text: string, init?: QueryInit): Answer<QueryAnswer>;
}

/**
 * A query engine on its own instance of the module, from the bytes of the module or a compiled `WebAssembly.Module`.
 * Each engine holds its own graph. After a call that stopped the module (out of memory, stack exhausted), the engine
 * answers errors only: create a new one.
 */
export function createQueryEngine(source: BufferSource | WebAssembly.Module): Promise<QueryEngine>;

/**
 * Loads the module (by default the one shipped with this package) and creates an engine on it. In a browser it is fetched;
 * from a `file:` URL (Node) it is read from disk. `fetchBytes` replaces the loader, for example in tests.
 */
export function loadQueryEngine(
  url?: string | URL,
  fetchBytes?: (url: string | URL) => Promise<BufferSource | WebAssembly.Module>,
): Promise<QueryEngine>;
