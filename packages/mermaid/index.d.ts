/** Provisional (#1183, ADR 0061): the format adapter for Mermaid's flowchart and state diagram text. No dependency. */
export type Direction = 'tb' | 'bt' | 'lr' | 'rl';
export interface MermaidNode { id: string; kind: string; label: string; parentId: string | null; shape?: 'circle' | 'polygon'; points?: number[][] }
export interface MermaidEdge { id: string; kind: string; source: string; target: string }
export interface MermaidGraph { defaultDirection: Direction; containerDirections?: Record<string, Direction>; nodes: MermaidNode[]; edges: MermaidEdge[] }
export interface MermaidDiagram {
  diagram: 'flowchart' | 'state';
  /** The profile of `@arqlet/profiles` whose kinds the graph uses. */
  profile: 'flowchart' | 'state-machine';
  graph: MermaidGraph;
  /** Edge texts by id, for `applyProfile`: `edges[id].text` (flowchart) or `transitions[id].trigger` (state diagram, the whole text). */
  model: { edges?: Record<string, { text: string }>; transitions?: Record<string, { trigger: string }> };
}
/** A syntax error of the text: `line` and `column` count from 1. */
export class ParseError extends Error {
  constructor(message: string, line: number, column: number);
  readonly line: number;
  readonly column: number;
  /** The message without the position. */
  readonly detail: string;
}
/** Reads a flowchart or a state diagram. Throws a `ParseError`. */
export function readMermaid(text: string): MermaidDiagram;
export function parseFlowchart(text: string): { graph: MermaidGraph; edgeLabels: Record<string, string>; direction: Direction };
export function parseStateDiagram(text: string): { graph: MermaidGraph; edgeTexts: Record<string, string> };
/** The text of a graph of the flowchart kinds; throws for what the subset cannot say. */
export function writeFlowchart(graph: { nodes: MermaidNode[]; edges: MermaidEdge[]; defaultDirection?: Direction; containerDirections?: Record<string, Direction> }, edgeLabels?: Record<string, string>): string;
