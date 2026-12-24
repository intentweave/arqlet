// Provisional (#1183, ADR 0061): the format adapter for Mermaid's text form. It reads a flowchart or a state diagram into the
// engine's graph form and the model texts of the notation profile named beside it. It reads a diagram, it analyses nothing; no
// engine code, no DOM, no dependency. What it cannot read it refuses with line and column.
import {ParseError} from './error.js';
import {parseFlowchart} from './flowchart.js';
import {parseStateDiagram} from './state.js';

export {ParseError, parseFlowchart, parseStateDiagram};
export {writeFlowchart} from './flowchart.js';

/**
 * Reads a Mermaid flowchart or state diagram. Returns `{diagram, profile, graph, model}`: `profile` names the profile of
 * `@arqlet/profiles` whose kinds `graph` uses, `model` holds the texts of the edges for `applyProfile`. Throws a `ParseError`.
 */
export function readMermaid(text) {
  const lines = String(text).split(/\r\n?|\n/);
  const index = lines.findIndex(line => !/^\s*(%%(?!\{).*)?$/.test(line));
  if (index < 0) throw new ParseError('the diagram is empty: it starts with "flowchart", "graph" or "stateDiagram-v2"', 1, 1);
  const line = lines[index];
  const column = line.length - line.trimStart().length + 1;
  const fail = message => { throw new ParseError(message, index + 1, column); };
  const word = line.trim().split(/[\s;]/)[0];
  if (word.startsWith('%%{')) fail('a directive "%%{...}%%" is not supported');
  if (word === '---') fail('frontmatter ("---") is not supported');
  if (/^stateDiagram(-v2)?$/.test(word)) {
    const {graph, edgeTexts} = parseStateDiagram(text);
    return {diagram: 'state', profile: 'state-machine', graph, model: {transitions: texts(edgeTexts, 'trigger')}};
  }
  if (!/^(flowchart|graph)(-elk)?$/.test(word)) fail(`"${word}" is not supported: a diagram is a "flowchart" (or "graph") or a "stateDiagram"`);
  const {graph, edgeLabels} = parseFlowchart(text);
  return {diagram: 'flowchart', profile: 'flowchart', graph, model: {edges: texts(edgeLabels, 'text')}};
}

const texts = (byId, field) => Object.fromEntries(Object.entries(byId).map(([id, text]) => [id, {[field]: text}]));
